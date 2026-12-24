//! Headless states of Welcome and setup (`--scene onboarding-…`). Every scene shows Welcome on
//! the launch's daemon without reading the book; the import scenes open a folder as the picker
//! would (`--import-path <dir>`, default: the launch book's own folder).

use rune::TextEdit;
use serde_json::json;

use super::model::{BackendKind, BackendMode, DbMode};
use super::projects;
use crate::app::{App, ThemeMode};
use crate::i18n::Lang;
use crate::settings::aiform::{self as af, Slot};

/// Welcome, freshly mounted, without the regtest probe (a scene shows the page itself).
fn welcome(a: &mut App) {
    a.onboarding.identity = None;
    super::enter_welcome_with(a, false);
}

fn setup_at(a: &mut App, step: usize) {
    welcome(a);
    super::begin_setup(a);
    a.onboarding.step = step;
    super::prime(a);
}

fn light(a: &mut App) {
    a.prefs.theme = ThemeMode::Light;
}

fn de(a: &mut App) {
    a.prefs.lang = Lang::De;
}

fn custom_electrum(a: &mut App) {
    setup_at(a, 1);
    super::choose_existing(a);
}

fn security_filled(a: &mut App) {
    setup_at(a, 3);
    let f = &mut a.onboarding.form;
    f.passphrase = TextEdit::new("aaaaaaaaaaaa");
    f.confirm = TextEdit::new("aaaaaaaaaaab");
    a.onboarding.touched.insert("database-passphrase-confirm");
}

fn review(a: &mut App) {
    setup_at(a, 4);
    let f = &mut a.onboarding.form;
    f.backend_mode = Some(BackendMode::Default);
    f.public_server = Some(super::model::AUSTRIA_PAIR);
    f.passphrase = TextEdit::new("correct horse battery staple");
    f.confirm = TextEdit::new("correct horse battery staple");
    f.recovery_ack = true;
}

/// Review after the plaintext path (what the parity recipe can type: no passphrase).
fn review_plain(a: &mut App) {
    setup_at(a, 4);
    let f = &mut a.onboarding.form;
    f.backend_mode = Some(BackendMode::Default);
    f.public_server = Some(super::model::AUSTRIA_PAIR);
    f.db_mode = DbMode::Plaintext;
    f.plaintext_ack = true;
}

/// Opens a folder as the picker would and loads its books.
fn import(a: &mut App) {
    welcome(a);
    let path = crate::app::flag(rune::extra_args(), "--import-path")
        .map(std::path::PathBuf::from)
        .or_else(|| {
            a.onboarding
                .seed
                .as_ref()
                .and_then(|s| s.parent().map(std::path::Path::to_path_buf))
        });
    if let Some(p) = path {
        super::picked(a, &p);
        super::pump_until(
            a,
            |a| !a.onboarding.loading_profiles,
            std::time::Duration::from_secs(20),
        );
    }
}

/// SYNTHETIC: an encrypted folder waiting for its passphrase (no daemon restart; the paths are
/// placeholders).
fn import_encrypted(a: &mut App) {
    encrypted_at(a, "/Users/me/Kassiber");
}

/// The welcome screen with the encrypted folder at `root` picked, its passphrase focused.
fn encrypted_at(a: &mut App, root: &str) {
    welcome(a);
    a.onboarding.import_selection = Some(projects::Selection {
        state_root: root.into(),
        data_root: format!("{root}/data"),
        database: format!("{root}/data/kassiber.sqlite3"),
        encrypted: true,
    });
    a.onboarding.import_pass.focused = true;
}

/// Worst-case values for the overflow scenes: a long book name, a custom backend with a long
/// name and host, then the step `step` shows them.
fn long_values(a: &mut App, step: usize) {
    setup_at(a, step);
    let f = &mut a.onboarding.form;
    f.workspace = TextEdit::new("Familie Musterhuber Holding — Bitcoin-Buchhaltung 2017 bis 2026");
    f.backend_mode = Some(BackendMode::Custom);
    f.backend_kind = BackendKind::Electrum;
    f.backend_name =
        TextEdit::new("Home node behind the garage router — Fulcrum on the Raspberry Pi 5");
    // One full 63-character DNS label with no hyphen: nothing to break at but the dots.
    f.backend_host = TextEdit::new(
        "averylongselfhostedhostnamewithnohyphensthatfillsawholednslabel.home.example.internal",
    );
    f.backend_url =
        TextEdit::new("https://mempool.a-very-long-self-hosted-hostname.home.example.internal/api");
    f.passphrase = TextEdit::new("correct horse battery staple");
    f.confirm = TextEdit::new("correct horse battery staple");
    f.recovery_ack = true;
}

/// SYNTHETIC: an encrypted folder at a deep path waiting for its passphrase.
fn import_long(a: &mut App) {
    encrypted_at(
        a,
        "/Users/me/Library/Mobile Documents/com~apple~CloudDocs/Steuer/Kassiber Archiv 2017–2026/Familie Musterhuber",
    );
    a.onboarding.import_path_visible = true;
}

/// SYNTHETIC: [`import_long`] unlocked: a book with a long unbroken name and two profiles
/// whose names differ only at the end (nothing is opened; the books are placeholders).
fn import_long_unlocked(a: &mut App) {
    import_long(a);
    a.onboarding.import_path_visible = false;
    a.onboarding.import_unlocked = true;
    a.onboarding.import_pass.focused = false;
    let profile = |id: &str, year: &str, active: bool| {
        json!({
            "id": id,
            "name": format!("Familie Musterhuber Holding — Steuererklärung Einkommen {year}"),
            "active": active,
            "taxPolicy": "Austrian moving average (Gleitender Durchschnittspreis)",
            "accounts": 4,
            "wallets": 12,
        })
    };
    a.onboarding.import_snapshot = Some(json!({"workspaces": [{
        "name": "FamilieMusterhuberHoldingBitcoinBuchhaltungArchiv2017bis2026WienInnereStadtNotariat",
        "currency": "eur",
        "jurisdiction": "at",
        "profiles": [
            profile("scene-profile-2024", "2024", true),
            profile("scene-profile-2025", "2025", false),
        ],
    }]}));
}

// A fresh book with the managed backend. No installation or network requests.
fn node_overview(a: &mut App, stage: &str) {
    let kind = "ui.backends.settings.list";
    let data = json!({"backends":[{
        "name":"kassiber-core", "kind":"bitcoinrpc", "url":"http://127.0.0.1:38329",
        "chain":"bitcoin", "network":"main"
    }]});
    a.reads.insert(
        kind.into(),
        crate::app::Reply {
            kind: kind.into(),
            data,
            error: None,
            error_detail: serde_json::Value::Null,
            elapsed: std::time::Duration::ZERO,
        },
    );
    super::node::preview(a, stage);
    a.onboarding.node.setup = false;
}

fn rpc_overview(a: &mut App) {
    a.onboarding
        .identity
        .get_or_insert_with(Default::default)
        .backend_setup_mode = Some("custom".into());
    let kind = "ui.backends.settings.list";
    a.reads.insert(kind.into(), crate::app::Reply {
        kind: kind.into(),
        data: json!({"backends":[{"name":"home-node", "kind":"bitcoinrpc", "url":"http://127.0.0.1:8332",
            "chain":"bitcoin", "network":"main", "is_default":true, "has_cookiefile":false}]}),
        error: None, error_detail: serde_json::Value::Null, elapsed: std::time::Duration::ZERO,
    });
}

pub static SCENES: &[crate::app::Scene] = &[
    ("onboarding-rpc-overview", rpc_overview),
    ("onboarding-rpc-editor", |a| {
        rpc_overview(a);
        super::node::add_credentials(a);
    }),
    ("onboarding-rpc-review", |a| {
        review(a);
        super::choose_existing(a);
        super::choose_protocol(a, BackendKind::BitcoinRpc);
        a.onboarding.form.backend_url = TextEdit::new("http://127.0.0.1:8332");
    }),
    ("onboarding-node-existing", |a| {
        setup_at(a, 1);
        a.onboarding.node.setup = true;
        super::node::prime(a);
        a.onboarding.node.pruned = true;
        a.onboarding.node.status = json!({"stage":"idle","installed":false,"available_gb":400,
            "pruned":true,"existing":true,"configured":false,
            "location_id":"preview","data_dir":"/Volumes/Bitcoin SSD/Bitcoin"});
    }),
    // Adopted, started once and stopped: the note about its blocks stays.
    ("onboarding-node-existing-stopped", |a| {
        setup_at(a, 1);
        a.onboarding.node.setup = true;
        super::node::prime(a);
        a.onboarding.node.pruned = true;
        a.onboarding.node.status = json!({"stage":"stopped","installed":true,"available_gb":400,
            "pruned":true,"existing":true,"configured":true,
            "location_id":"saved","data_dir":"/Volumes/Bitcoin SSD/Bitcoin"});
    }),
    ("onboarding-node-in-use", |a| {
        setup_at(a, 1);
        a.onboarding.node.setup = true;
        super::node::prime(a);
        a.onboarding.node.status = json!({"stage":"in_use","installed":true,"available_gb":400,
            "pruned":false,"existing":true,"configured":false,
            "location_id":"preview","data_dir":"/Volumes/Bitcoin SSD/Bitcoin"});
    }),
    ("onboarding-core-not-found", |a| {
        setup_at(a, 1);
        super::choose_existing(a);
        super::choose_protocol(a, BackendKind::BitcoinRpc);
        super::node::no_node_found(a);
    }),
    ("onboarding-node-overview", |a| node_overview(a, "syncing")),
    ("onboarding-node-ready", |a| node_overview(a, "synced")),
    ("onboarding-start", welcome),
    #[cfg(all(feature = "pro", feature = "tooling"))]
    ("onboarding-join", |a| {
        welcome(a);
        crate::settings::devices::sample(a, "join")
    }),
    #[cfg(all(feature = "pro", feature = "tooling"))]
    ("onboarding-compare", |a| {
        welcome(a);
        crate::settings::devices::sample(a, "compare")
    }),
    #[cfg(all(feature = "pro", feature = "tooling"))]
    ("onboarding-copy", |a| {
        welcome(a);
        crate::settings::devices::sample(a, "preview")
    }),
    ("onboarding-demo-choice", |a| {
        welcome(a);
        a.demo.chooser = Some("onb-demo");
    }),
    ("onboarding-start-light", |a| {
        light(a);
        welcome(a);
    }),
    ("onboarding-start-de", |a| {
        de(a);
        welcome(a);
    }),
    ("onboarding-start-narrow", welcome),
    // The dev-seeded launch's tile, held on screen (the web opens it at once).
    ("onboarding-start-regtest", |a| {
        welcome(a);
        a.onboarding.regtest = Some(
            json!({"current_workspace": "Regtest Demo", "current_profile": "Regtest Demo", "database_encrypted": false}),
        );
    }),
    ("onboarding-lang", |a| {
        welcome(a);
        a.onboarding.lang_open = true;
    }),
    ("onboarding-tax-details", |a| {
        setup_at(a, 0);
        a.onboarding.tax_expanded = true;
    }),
    ("onboarding-security-ready", |a| {
        review(a);
        a.onboarding.step = super::SECURITY_STEP;
    }),
    ("onboarding-essentials", |a| setup_at(a, 0)),
    ("onboarding-essentials-light", |a| {
        light(a);
        setup_at(a, 0);
    }),
    ("onboarding-essentials-de", |a| {
        de(a);
        setup_at(a, 0);
    }),
    ("onboarding-essentials-generic", |a| {
        setup_at(a, 0);
        let f = &mut a.onboarding.form;
        f.tax_country = "generic".into();
        f.gains = "FIFO".into();
        f.long_term_days = TextEdit::new("0");
    }),
    ("onboarding-essentials-preview", |a| {
        setup_at(a, 0);
        let f = &mut a.onboarding.form;
        f.tax_country = "de".into();
        f.gains = "FIFO".into();
    }),
    ("onboarding-essentials-country", |a| {
        setup_at(a, 0);
        a.onboarding.select = Some("onb-tax-country".into());
    }),
    ("onboarding-sync", |a| setup_at(a, 1)),
    ("onboarding-node", |a| {
        setup_at(a, 1);
        a.onboarding.node.setup = true;
        super::node::prime(a);
    }),
    // Too small even for space-saving, which the drive preselected; the start was asked for.
    ("onboarding-node-disk-risk", |a| {
        setup_at(a, 1);
        a.onboarding.node.setup = true;
        a.onboarding.node.status =
            json!({"stage":"idle","login_available":true,"installed":false,"available_gb":30});
        a.onboarding.node.pruned = true;
        a.onboarding.node.warned = true;
    }),
    // A drive with room for space-saving but not an archive: space-saving is preselected.
    ("onboarding-node-small-drive", |a| {
        setup_at(a, 1);
        a.onboarding.node.setup = true;
        a.onboarding.node.status = json!({"stage":"idle","login_available":true,"installed":false,"available_gb":320,"data_dir":"/home/alex/.local/share/kassiber/bitcoin-core/main"});
        a.onboarding.node.pruned = true;
    }),
    ("onboarding-node-archive", |a| {
        setup_at(a, 1);
        a.onboarding.node.setup = true;
        a.onboarding.node.status = json!({"stage":"idle","login_available":true,"installed":false,"available_gb":1500,"data_dir":"/home/alex/.local/share/kassiber/bitcoin-core/main"});
    }),
    ("onboarding-node-background", |a| {
        setup_at(a, 1);
        super::node::preview(a, "syncing");
        let node = &mut a.onboarding.node;
        node.status["background"] = json!(true);
        node.status["autostart"] = json!(true);
        node.status["tor_installed"] = json!(true);
    }),
    ("onboarding-node-external", |a| {
        setup_at(a, 1);
        a.onboarding.node.setup = true;
        a.onboarding.node.status = json!({"stage":"idle","login_available":true,"installed":false,"available_gb":1820,
            "location_id":"preview","data_dir":"/Volumes/Bitcoin SSD/Kassiber Bitcoin Core"});
    }),
    ("onboarding-node-detached", |a| {
        setup_at(a, 1);
        a.onboarding.node.setup = true;
        a.onboarding.node.status = json!({"stage":"drive","installed":true,"autostart":true,"pruned":false,
            "location_id":"preview","data_dir":"/Volumes/Bitcoin SSD/Kassiber Bitcoin Core"});
    }),
    ("onboarding-node-direct", |a| {
        setup_at(a, 1);
        a.onboarding.node.setup = true;
        a.onboarding.node.direct = true;
        a.onboarding.node.status =
            json!({"stage":"idle","login_available":true,"installed":false,"available_gb":1500});
    }),
    ("onboarding-node-tor-unavailable", |a| {
        setup_at(a, 1);
        a.onboarding.node.setup = true;
        a.onboarding.node.existing_tor = true;
        a.onboarding.node.status =
            json!({"stage":"tor","tor_only":true,"installed":false,"available_gb":1500});
    }),
    ("onboarding-node-tor-install", |a| {
        setup_at(a, 1);
        super::node::preview(a, "tor_download");
        a.onboarding.node.status["installed"] = json!(false);
    }),
    ("onboarding-node-tor-connect", |a| {
        setup_at(a, 1);
        super::node::preview(a, "tor_connecting");
        a.onboarding.node.status["installed"] = json!(false);
    }),
    ("onboarding-node-tor-bridge", |a| {
        setup_at(a, 1);
        super::node::preview(a, "tor_bridge");
        a.onboarding.node.status["installed"] = json!(false);
    }),
    ("onboarding-node-unknown", |a| {
        setup_at(a, 1);
        super::node::preview(a, "syncing");
        a.onboarding.node.unknown = true;
    }),
    ("onboarding-node-syncing", |a| {
        setup_at(a, 1);
        super::node::preview(a, "syncing");
    }),
    ("onboarding-node-downloading", |a| {
        setup_at(a, 1);
        super::node::preview(a, "downloading");
    }),
    ("onboarding-node-review", |a| {
        review(a);
        super::node::preview(a, "syncing");
    }),
    ("onboarding-node-error", |a| {
        review(a);
        super::node::preview(a, "download");
    }),
    ("onboarding-node-pruned", |a| {
        setup_at(a, 1);
        a.onboarding.node.setup = true;
        a.onboarding.node.pruned = true;
        super::node::prime(a);
    }),
    ("onboarding-sync-default", |a| {
        setup_at(a, 1);
        a.onboarding.form.backend_mode = Some(BackendMode::Default);
    }),
    ("onboarding-sync-public-server", |a| {
        setup_at(a, 1);
        let f = &mut a.onboarding.form;
        f.backend_mode = Some(BackendMode::Default);
        f.public_server = Some("electrum-blockstream");
        f.include_liquid = true;
    }),
    ("onboarding-sync-public-server-list", |a| {
        setup_at(a, 1);
        a.onboarding.form.backend_mode = Some(BackendMode::Default);
        a.onboarding.select = Some("onb-public-server".into());
    }),
    ("onboarding-sync-light", |a| {
        light(a);
        setup_at(a, 1);
        a.onboarding.form.backend_mode = Some(BackendMode::Default);
    }),
    ("onboarding-sync-de", |a| {
        de(a);
        setup_at(a, 1);
        a.onboarding.form.backend_mode = Some(BackendMode::Default);
    }),
    ("onboarding-sync-custom", custom_electrum),
    ("onboarding-sync-rpc", |a| {
        custom_electrum(a);
        super::choose_protocol(a, BackendKind::BitcoinRpc);
    }),
    ("onboarding-sync-advanced", |a| {
        custom_electrum(a);
        a.onboarding.advanced_connection = true;
    }),
    ("onboarding-sync-custom-onion", |a| {
        custom_electrum(a);
        let f = &mut a.onboarding.form;
        f.backend_kind = BackendKind::Esplora;
        f.backend_url = TextEdit::new("abcdefghijklmnop.onion/api");
    }),
    ("onboarding-sync-offline", |a| {
        setup_at(a, 1);
        a.onboarding.form.backend_mode = Some(BackendMode::Skip);
    }),
    ("onboarding-ai", |a| {
        setup_at(a, 2);
        a.onboarding.form.backend_mode = Some(BackendMode::Default);
    }),
    ("onboarding-ai-light", |a| {
        light(a);
        setup_at(a, 2);
        a.onboarding.form.backend_mode = Some(BackendMode::Default);
    }),
    ("onboarding-ai-de", |a| {
        de(a);
        setup_at(a, 2);
        a.onboarding.form.backend_mode = Some(BackendMode::Default);
    }),
    // Each way opened in place (nothing is contacted: onboarding saves the choice at the end).
    ("onboarding-ai-remote", |a| {
        setup_at(a, 2);
        a.onboarding.form.backend_mode = Some(BackendMode::Default);
        af::scene_pick(a, Slot::Onboarding, "api", "openai");
    }),
    ("onboarding-ai-local", |a| {
        setup_at(a, 2);
        a.onboarding.form.backend_mode = Some(BackendMode::Default);
        af::scene_pick(a, Slot::Onboarding, "local", "ollama");
    }),
    ("onboarding-ai-local-de", |a| {
        de(a);
        setup_at(a, 2);
        a.onboarding.form.backend_mode = Some(BackendMode::Default);
        af::scene_pick(a, Slot::Onboarding, "local", "ollama");
    }),
    ("onboarding-ai-subscription", |a| {
        setup_at(a, 2);
        a.onboarding.form.backend_mode = Some(BackendMode::Default);
        af::choose_route(a, Slot::Onboarding, "app");
        let f = &mut a.onboarding.form.ai;
        f.agent = Some("claude");
        f.kind = "remote".into();
        f.name = TextEdit::new("Claude");
        f.base_url = TextEdit::new("claude-cli://default");
    }),
    ("onboarding-ai-off", |a| {
        setup_at(a, 2);
        a.onboarding.form.backend_mode = Some(BackendMode::Default);
        a.onboarding.form.ai_off = true;
    }),
    ("onboarding-ai-off-light", |a| {
        light(a);
        setup_at(a, 2);
        a.onboarding.form.backend_mode = Some(BackendMode::Default);
        a.onboarding.form.ai_off = true;
    }),
    ("onboarding-ai-offline", |a| {
        setup_at(a, 2);
        a.onboarding.form.backend_mode = Some(BackendMode::Skip);
    }),
    ("onboarding-security", |a| {
        setup_at(a, 3);
        a.onboarding.form.passphrase.focused = true;
    }),
    ("onboarding-security-light", |a| {
        light(a);
        setup_at(a, 3);
    }),
    ("onboarding-security-de", |a| {
        de(a);
        setup_at(a, 3);
    }),
    ("onboarding-security-filled", security_filled),
    ("onboarding-security-plaintext", |a| {
        setup_at(a, 3);
        a.onboarding.form.db_mode = DbMode::Plaintext;
    }),
    ("onboarding-security-credentials", |a| {
        setup_at(a, 3);
        a.onboarding.can_migrate_credentials = true;
        a.onboarding.form.migrate_credentials = true;
    }),
    ("onboarding-review-credentials", |a| {
        review(a);
        a.onboarding.can_migrate_credentials = true;
    }),
    ("onboarding-review-restricted", |a| {
        review(a);
        let ai = &mut a.onboarding.form.ai;
        ai.route = Some("app");
        ai.agent = Some("claude");
        ai.remote_ack = true;
        ai.restrict = true;
    }),
    ("onboarding-review", review),
    ("onboarding-review-light", |a| {
        light(a);
        review(a);
    }),
    ("onboarding-review-de", |a| {
        de(a);
        review(a);
    }),
    ("onboarding-review-plain", review_plain),
    ("onboarding-review-plain-light", |a| {
        light(a);
        review_plain(a);
    }),
    ("onboarding-review-plain-de", |a| {
        de(a);
        review_plain(a);
    }),
    ("onboarding-review-offline-encrypted", |a| {
        review(a);
        a.onboarding.form.backend_mode = Some(BackendMode::Skip);
    }),
    ("onboarding-review-offline", |a| {
        review(a);
        let f = &mut a.onboarding.form;
        f.backend_mode = Some(BackendMode::Skip);
        f.db_mode = DbMode::Plaintext;
        f.plaintext_ack = true;
    }),
    ("onboarding-finish-error", |a| {
        review(a);
        a.onboarding.finish_error = Some(crate::i18n::t("onboarding:shell.finishError"));
    }),
    // Worst-case names, hosts and paths: each cuts or wraps inside its box.
    ("onboarding-essentials-long", |a| long_values(a, 0)),
    ("onboarding-sync-long", |a| long_values(a, 1)),
    ("onboarding-review-long", |a| long_values(a, 4)),
    ("onboarding-review-long-de", |a| {
        de(a);
        long_values(a, 4);
    }),
    ("onboarding-import-long", import_long),
    ("onboarding-import-many", |a| {
        import_long_unlocked(a);
        let groups: Vec<_> = ["Privat", "Verein"]
            .iter()
            .enumerate()
            .map(|(index, group)| {
                let books: Vec<_> = (2021..=2026)
                    .map(|year| {
                        json!({
                            "id":format!("scene-{index}-{year}"), "name":format!("Buch {year}"),
                            "active":index==0 && year == 2026, "accounts":2, "wallets":1
                        })
                    })
                    .collect();
                json!({"name":group, "currency":"EUR", "jurisdiction":"AT", "profiles":books})
            })
            .collect();
        a.onboarding.import_snapshot = Some(json!({"workspaces":groups}));
    }),
    ("onboarding-import-long-unlocked", import_long_unlocked),
    ("onboarding-import-long-unlocked-de", |a| {
        de(a);
        import_long_unlocked(a);
    }),
    ("onboarding-import", import),
    ("onboarding-import-light", |a| {
        light(a);
        import(a);
    }),
    ("onboarding-import-de", |a| {
        de(a);
        import(a);
    }),
    ("onboarding-import-encrypted", import_encrypted),
    ("onboarding-import-error", |a| {
        welcome(a);
        a.onboarding.import_error = Some("Choose a Kassiber project folder containing data/kassiber.sqlite3, or choose the data folder itself.".into());
    }),
];

#[cfg(all(test, feature = "tooling"))]
fn setup_runtime(size: (f32, f32)) -> rune::Runtime<App> {
    let app = rune::App::new(rune::AppSpec::<App> {
        fonts: crate::FONTS,
        families: (crate::sans_stack(), crate::MONO),
        setup: Some(crate::setup),
        ..rune::AppSpec::new("Kassiber", size, crate::app::tests::quiet_app, crate::view)
    });
    let mut rt = app.headless_runtime(size, rune::Env::new(true, 1.));
    super::enter_welcome_with(&mut rt.state, false);

    rt.state.onboarding.flow = super::Flow::Setup;
    rt
}

#[cfg(all(test, feature = "tooling"))]
fn click(rt: &mut rune::Runtime<App>, key: &str) {
    for _ in 0..3 {
        rt.frame(1. / 60.);
    }
    let (x, y) = rt.find(key).unwrap_or_else(|| panic!("missing {key}"));
    rt.pointer_move(x, y);
    rt.pointer_down(x, y);
    rt.pointer_up(x, y);
    rt.frame(1. / 60.);
}

#[cfg(all(test, feature = "tooling"))]
#[test]
fn managed_node_tor_checkbox_is_independent_of_pruning() {
    let mut rt = setup_runtime((1280., 1000.));
    rt.state.onboarding.step = 1;
    let node = &mut rt.state.onboarding.node;
    node.setup = true;
    node.status = json!({"stage":"tor","installed":false,"available_gb":1500});
    assert!(!node.direct && !node.pruned);
    click(&mut rt, "node-tor-source");
    assert!(rt.state.onboarding.node.existing_tor);
    click(&mut rt, "node-tor-source");
    assert!(!rt.state.onboarding.node.existing_tor);
    click(&mut rt, "node-tor-only");
    assert!(rt.state.onboarding.node.direct);
    assert!(!rt.state.onboarding.node.pruned);
    click(&mut rt, "node-prune");
    click(&mut rt, "node-tor-only");
    assert!(!rt.state.onboarding.node.direct);
    assert!(rt.state.onboarding.node.pruned);
    click(&mut rt, "node-archive");
    assert!(!rt.state.onboarding.node.pruned);
    assert!(!rt.state.onboarding.node.direct);
    click(&mut rt, "onb-back");
    assert!(!rt.state.onboarding.node.setup);
    assert_eq!(rt.state.onboarding.step, 1);
}

#[cfg(all(test, feature = "tooling"))]
#[test]
fn disconnected_drive_offers_a_check_without_an_install_or_start() {
    let mut rt = setup_runtime((900., 640.));
    rt.state.onboarding.step = 1;
    let node = &mut rt.state.onboarding.node;
    node.setup = true;
    node.status = json!({"stage":"drive","pruned":false,"location_id":"test","data_dir":"/Volumes/SSD/Kassiber Bitcoin Core"});
    for _ in 0..3 {
        rt.frame(1. / 60.);
    }
    assert!(rt.find("node-check-drive").is_some());
    for key in [
        "node-start",
        "node-folder",
        "node-default",
        "node-risk",
        "node-prune",
    ] {
        assert!(rt.find(key).is_none());
    }
}

#[cfg(all(test, feature = "tooling"))]
#[test]
fn welcome_controls_fit_and_menus_have_accessible_names() {
    for size in [(640., 540.), (2000., 1255.)] {
        for lang in Lang::ALL {
            for trigger in ["onb-lang", "onb-demo"] {
                let mut rt = setup_runtime(size);
                rt.state.onboarding.flow = super::Flow::Start;
                rt.state.prefs.lang = lang;
                rt.state.prefs.scale = 1.2;
                for _ in 0..3 {
                    rt.frame(1. / 60.);
                }
                let elements = rt.elements();
                for key in [
                    "onb-create",
                    "onb-open",
                    "onb-start-with-files",
                    "onb-demo",
                    #[cfg(feature = "pro")]
                    "onb-join",
                    "onb-lang",
                ] {
                    let [x, y, w, h] = elements
                        .iter()
                        .find(|e| e.key.as_deref() == Some(key))
                        .expect("welcome control")
                        .rect;
                    assert!(
                        x >= 0.
                            && y >= 0.
                            && w > 0.
                            && h > 0.
                            && x + w <= size.0
                            && y + h <= size.1,
                        "{key} clipped at {size:?} in {lang:?}"
                    );
                }
                let findings = crate::checks::a11y_findings(&rt, &elements);
                assert!(findings.is_empty(), "{findings:?}");
                click(&mut rt, trigger);
                let findings = crate::checks::a11y_findings(&rt, &rt.elements());
                assert!(findings.is_empty(), "{trigger}: {findings:?}");
                assert!(
                    crate::i18n::missing().is_empty(),
                    "{:?}",
                    crate::i18n::missing()
                );
            }
        }
    }
}

#[cfg(all(test, feature = "tooling", feature = "pro"))]
#[test]
fn welcome_offers_folder_and_device_before_connecting() {
    let mut rt = setup_runtime((640., 540.));
    rt.state.onboarding.flow = super::Flow::Start;
    rt.frame(1. / 60.);
    assert!(rt.find("onb-open").is_some());
    assert!(!rt.state.onboarding.importing);
    assert!(!crate::settings::devices::welcome_open(&rt.state));
    click(&mut rt, "onb-join");
    assert!(crate::settings::devices::welcome_open(&rt.state));
}

#[cfg(all(test, feature = "tooling"))]
#[test]
fn welcome_has_no_assistant_panel_or_composer_until_a_book_opens() {
    let mut app = crate::app::tests::quiet_app();
    welcome(&mut app);
    app.prefs.ai_features = true;
    app.assistant.tab_open = true;
    app.settings.prefs.closed_bar = "composer";
    app.prefs.right_panel_open = true;
    assert!(!crate::assistant::panel_shown(&app));
    app.prefs.right_panel_open = false;
    assert!(crate::assistant::closed::bar_mode(&app).is_none());
    app.onboarding.identity = Some(Default::default());
    app.navigate("/overview");
    assert_eq!(crate::assistant::closed::bar_mode(&app), Some("composer"));
    app.prefs.right_panel_open = true;
    assert!(crate::assistant::panel_shown(&app));
}

#[cfg(all(test, feature = "tooling"))]
#[test]
fn welcome_keeps_demo_failure_visible_until_another_choice() {
    let mut rt = setup_runtime((640., 540.));
    welcome(&mut rt.state);
    rt.state.demo.error = Some("private detail".into());
    rt.frame(1. / 60.);
    assert!(rt.find("onb-demo-error").is_some());
    click(&mut rt, "onb-create");
    assert!(rt.state.demo.error.is_none());
}

#[cfg(all(test, feature = "tooling"))]
#[test]
#[ignore = "requires a CLI and disposable launch, demo and preference roots"]
fn welcome_opens_business_demo() {
    for var in [
        "KASSIBER_BIN",
        "KASSIBER_DEMO_DATA_ROOT",
        "KASSIBER_DEMO_ROOT",
        "KASSIBER_DESKTOP_PREFS_FILE",
        "KASSIBER_OFFLINE_PREFERENCE_FILE",
        "KASSIBER_AGENT_ACCESS_FILE",
    ] {
        assert!(
            std::env::var_os(var).is_some_and(|v| !v.is_empty()),
            "{var}"
        );
    }
    assert_eq!(std::env::var("KASSIBER_NO_EGRESS").as_deref(), Ok("1"));
    let size = (1600., 1000.);
    let app = rune::App::new(rune::AppSpec::<App> {
        fonts: crate::FONTS,
        families: (crate::sans_stack(), crate::MONO),
        setup: Some(crate::setup),
        poll: Some(crate::poll),
        ..rune::AppSpec::new("Kassiber", size, App::new, crate::view)
    });
    let mut rt = app.headless_runtime(size, rune::Env::new(true, 1.));
    super::enter_welcome_with(&mut rt.state, false);
    rt.state.prefs.ai_features = true;
    rt.state.prefs.right_panel_open = true;
    rt.state.assistant.tab_open = true;
    rt.state.sent.clear();
    click(&mut rt, "onb-demo");
    click(&mut rt, "onb-demo-business");
    assert!(rt.state.demo.busy());
    assert!(
        !rt.state
            .sent
            .iter()
            .any(|(kind, _)| kind == "ai.providers.list")
    );
    let start = std::time::Instant::now();
    while rt.state.demo.busy() && start.elapsed().as_secs() < 30 {
        std::thread::sleep(std::time::Duration::from_millis(15));
        rt.frame(1. / 60.);
    }
    rt.state.settle(std::time::Duration::from_secs(10));
    rt.frame(1. / 60.);
    assert!(
        rt.state.demo.active.is_some(),
        "demo failed: {:?}",
        rt.state.demo.error
    );
    assert_eq!(rt.state.route.path(), "/overview");
    assert!(rt.state.onboarding.validated);
    assert!(!super::shows(&rt.state));
    assert_eq!(
        rt.state.read("status").unwrap()["current_profile"],
        "Regtest Demo"
    );
}

#[cfg(all(test, feature = "tooling"))]
#[test]
fn welcome_offers_both_demos_without_starting_setup() {
    let mut rt = setup_runtime((640., 540.));
    rt.state.onboarding.flow = super::Flow::Start;
    click(&mut rt, "onb-demo");
    assert!(rt.find("onb-demo-private").is_some());
    assert!(rt.find("onb-demo-business").is_some());
    assert_eq!(rt.state.onboarding.flow, super::Flow::Start);
    assert!(!rt.state.demo.busy());
}

#[cfg(all(test, feature = "tooling"))]
#[test]
fn setup_requires_a_public_operator_and_offers_assistant_choices() {
    let mut rt = setup_runtime((1280., 1000.));
    rt.state.onboarding.flow = super::Flow::Start;
    click(&mut rt, "onb-create");
    super::folder_tests::deliver(
        &mut rt.state,
        super::TAG_FOLDER,
        json!({"workspaces":0}),
        None,
    );
    super::folder_tests::deliver(
        &mut rt.state,
        super::TAG_DEFAULTS,
        json!({"backends":[]}),
        None,
    );
    click(&mut rt, "onb-continue");
    assert_eq!(rt.state.onboarding.step, 1);
    assert!(rt.state.onboarding.form.backend_mode.is_none());
    assert!(rt.find("onb-sync-skip").is_some());
    rt.click("onb-sync-default");
    rt.click("onb-continue");
    assert_eq!(rt.state.onboarding.step, 1);
    assert!(rt.state.onboarding.form.public_server.is_none());
    assert!(rt.find("onb-public-server").is_some());
    rt.click("onb-public-server");
    rt.click("onb-public-server-opt-bitcoin-austria");
    assert_eq!(
        rt.state.onboarding.form.public_server,
        Some(super::model::AUSTRIA_PAIR)
    );
    rt.click("onb-continue");
    assert_eq!(rt.state.onboarding.step, 2);
    for way in ["onb-ai-way-app", "onb-ai-way-api", "onb-ai-way-local"] {
        assert!(rt.find(way).is_some(), "missing {way}");
    }
    rt.click("onb-ai-way-app");
    rt.click("onb-ai-agent-claude");
    rt.click("onb-ai-restrict");
    assert!(rt.state.onboarding.form.ai.restrict);
    assert!(!rt.state.onboarding.form.ai_complete());
    rt.click("onb-ai-ack");
    assert!(rt.state.onboarding.form.ai_complete());
    rt.click("onb-ai-agent-codex");
    assert!(!rt.state.onboarding.form.ai_complete());
    rt.click("onb-ai-way-app");
    rt.click("onb-ai-way-off");
    assert!(rt.state.onboarding.form.ai_off);
    rt.click("onb-back");
    rt.update(|a, _| {
        a.onboarding.form.books_before = Some(true);
        a.onboarding.form.folder = super::Folder::Known {
            books: true,
            encrypted: false,
        };
        a.onboarding.form.public_server = None;
        a.prefs.ai_features = true;
    });
    rt.click("onb-continue");
    rt.click("onb-ai-features");
    assert_eq!(rt.state.onboarding.form.existing_ai_features, Some(false));
    assert!(rt.state.prefs.ai_features);
    assert!(rt.state.sent.iter().all(|(k, _)| !k.starts_with("ai.")
        && k != "ui.backends.electrum.test"
        && k != "ui.network.offline.set"));
}

#[cfg(all(test, feature = "tooling"))]
#[test]
fn onboarding_keeps_restriction_but_requires_acknowledgement_for_each_agent() {
    let mut rt = setup_runtime((1280., 1000.));
    rt.state.onboarding.step = 2;
    rt.state.onboarding.form.backend_mode = Some(BackendMode::Default);
    rt.click("onb-ai-way-app");
    rt.click("onb-ai-agent-claude");
    rt.click("onb-ai-restrict");
    assert!(rt.state.onboarding.form.ai.restrict);
    assert!(!rt.state.onboarding.form.ai_complete());
    rt.click("onb-ai-ack");
    assert!(rt.state.onboarding.form.ai_complete());
    rt.click("onb-ai-agent-codex");
    assert!(rt.state.onboarding.form.ai.restrict);
    assert!(!rt.state.onboarding.form.ai_complete());
    rt.click("onb-ai-way-app");
    assert!(rt.find("onb-ai-way-off").is_some());
    assert!(rt.state.sent.iter().all(|(k, _)| !k.starts_with("ai.")));
}

#[cfg(all(test, feature = "tooling"))]
#[test]
fn existing_node_can_change_protocol_and_return_to_offline_setup() {
    let mut rt = setup_runtime((1280., 840.));
    rt.state.onboarding.step = 1;
    click(&mut rt, "onb-sync-custom");
    assert_eq!(
        rt.state.onboarding.form.backend_mode,
        Some(BackendMode::Custom)
    );
    assert!(rt.state.onboarding.form.backend_host.text.is_empty());
    click(&mut rt, "onb-protocol-bitcoinrpc");
    let f = &mut rt.state.onboarding.form;
    assert_eq!(f.backend_kind, BackendKind::BitcoinRpc);
    assert!(f.backend_url.text.is_empty());
    f.backend_url = TextEdit::new("http://127.0.0.1:8332");
    f.core_ref = Some((f.backend_url.text.clone(), "local".into()));
    click(&mut rt, "onb-protocol-esplora");
    let f = &rt.state.onboarding.form;
    assert_eq!(f.backend_kind, BackendKind::Esplora);
    assert!(f.backend_url.text.is_empty() && f.core_ref.is_none());
    click(&mut rt, "onb-protocol-electrum");
    click(&mut rt, "onb-advanced");
    assert!(rt.state.onboarding.advanced_connection);
    click(&mut rt, "onb-back");
    assert_eq!(rt.state.onboarding.step, 1);
    assert_eq!(rt.state.onboarding.form.backend_mode, None);
    click(&mut rt, "onb-sync-custom");
    click(&mut rt, "onb-other");
    click(&mut rt, "onb-sync-skip");
    click(&mut rt, "onb-continue");
    assert_eq!(rt.state.onboarding.step, super::SECURITY_STEP);
}

#[cfg(all(test, feature = "tooling"))]
#[test]
fn offline_navigation_skips_ai_and_returns_to_the_same_book() {
    let check_frame = |rt: &rune::Runtime<App>| {
        let findings = crate::checks::a11y_findings(rt, &rt.elements());
        assert!(findings.is_empty(), "{findings:?}");
        let missing = crate::i18n::missing();
        assert!(missing.is_empty(), "{missing:?}");
    };
    for size in [(640., 540.), (1280., 800.)] {
        for lang in Lang::ALL {
            let mut rt = setup_runtime(size);
            rt.update(|a, _| {
                a.prefs.lang = lang;
                a.onboarding.form.folder = super::Folder::Known {
                    books: false,
                    encrypted: false,
                };
            });
            click(&mut rt, "onb-tax-details");
            assert!(rt.state.onboarding.tax_expanded);
            check_frame(&rt);
            click(&mut rt, "onb-continue");
            assert_eq!(rt.state.onboarding.step, 1);
            assert!(rt.state.onboarding.form.checks_enabled());
            rt.update(|a, _| a.onboarding.form.backend_mode = Some(BackendMode::Skip));
            click(&mut rt, "onb-continue");
            assert!(!rt.state.onboarding.form.checks_enabled());
            assert!(rt.find("onb-step-2").is_none());
            assert_eq!(rt.state.onboarding.step, super::SECURITY_STEP);
            for _ in 0..3 {
                rt.frame(1. / 60.);
            }
            for key in [
                "onb-back",
                "onb-continue",
                "database-passphrase",
                "database-passphrase-confirm",
                "recovery-ack",
            ] {
                let [x, y, w, h] = rt
                    .presented(key)
                    .unwrap_or_else(|| panic!("missing {key}"))
                    .0;
                assert!(
                    x >= 0. && y >= 0. && x + w <= size.0 && y + h <= size.1,
                    "{key} clipped at {size:?}"
                );
            }
            check_frame(&rt);
            click(&mut rt, "onb-back");
            assert_eq!(rt.state.onboarding.step, 1);
            click(&mut rt, "onb-step-0");
            assert_eq!(rt.state.onboarding.step, 0);
            click(&mut rt, "onb-tax-details");
            check_frame(&rt);
            click(&mut rt, "onb-continue");
            assert_eq!(rt.state.onboarding.step, 1);
            assert_eq!(
                rt.state.onboarding.form.backend_mode,
                Some(BackendMode::Skip)
            );
        }
    }
}

#[cfg(all(test, feature = "tooling"))]
#[test]
fn short_windows_keep_navigation_visible_and_named_in_both_languages() {
    for lang in [Lang::En, Lang::De] {
        let size = (900., 640.);
        let mut rt = setup_runtime(size);
        rt.state.prefs.lang = lang;
        for step in 0..super::STEPS.len() {
            rt.update(|a, _| {
                a.onboarding.step = step;
                if step == 1 {
                    super::node::preview(a, "downloading");
                }
            });
            for _ in 0..3 {
                rt.frame(1. / 60.);
            }
            let elements = rt.elements();
            for key in ["onb-back", "onb-continue"] {
                let [x, y, w, h] = elements
                    .iter()
                    .find(|e| e.key.as_deref() == Some(key))
                    .expect("wizard button")
                    .rect;
                assert!(
                    x >= 0. && y >= 0. && w > 0. && h > 0. && x + w <= size.0 && y + h <= size.1,
                    "{key} clipped on step {step}"
                );
            }
            let findings = crate::checks::a11y_findings(&rt, &elements);
            assert!(findings.is_empty(), "step {step}: {findings:?}");
        }
    }
}

#[cfg(test)]
#[test]
fn manual_rpc_handoff_uses_the_new_backend_even_beside_an_existing_node() {
    let mut a = crate::app::tests::quiet_app();
    rpc_overview(&mut a);
    a.locked = false;
    a.onboarding.node.setup_backend = Some("new-node".into());
    let rows = a.reads.get_mut("ui.backends.settings.list").unwrap().data["backends"]
        .as_array_mut()
        .unwrap();
    let mut new = rows[0].clone();
    new["name"] = json!("new-node");
    new["is_default"] = json!(false);
    rows.push(new);
    rows.push(json!({"name":"kassiber-core", "kind":"bitcoinrpc", "url":"http://127.0.0.1:38329", "chain":"bitcoin", "network":"main", "has_cookiefile":true}));
    super::node::add_credentials(&mut a);
    assert_eq!(a.settings.backend.initial.as_ref().unwrap().id, "new-node");
}

#[cfg(test)]
#[test]
fn manual_rpc_handoff_targets_only_the_unconfigured_default() {
    let mut a = crate::app::tests::quiet_app();
    rpc_overview(&mut a);
    a.locked = false;
    assert!(super::node::has_next_action(&a));
    super::node::add_credentials(&mut a);
    let form = &a.settings.backend;
    assert!(a.shell.settings_open && form.open);
    assert_eq!(form.initial.as_ref().unwrap().id, "home-node");
    assert_eq!(form.auth, "basic");
    assert!(form.auth_val.text.is_empty() && form.auth_val2.text.is_empty());
    assert_eq!(form.test, "idle");
    for (flag, value) in [
        ("has_cookiefile", true),
        ("has_username", true),
        ("has_auth_header", true),
        ("is_default", false),
    ] {
        rpc_overview(&mut a);
        a.reads.get_mut("ui.backends.settings.list").unwrap().data["backends"][0][flag] =
            json!(value);
        assert!(!super::node::has_next_action(&a), "{flag}");
    }
}

// A reproducible UI state walk. Use the real Rune layout, hit testing and
// accessibility tree. No click in this walk can request an install or a probe.
#[cfg(all(test, feature = "tooling"))]
#[test]
fn randomized_setup_controls_and_interruptions() {
    let mut seed = 0x5eed_c0de_u32;
    let mut pick = |limit: usize| {
        seed ^= seed << 13;
        seed ^= seed >> 17;
        seed ^= seed << 5;
        seed as usize % limit
    };
    let stages = [
        "idle",
        "tor",
        "tor_download",
        "tor_verifying",
        "tor_connecting",
        "tor_bridge",
        "tor_timeout",
        "starting",
        "downloading",
        "verifying",
        "syncing",
        "synced",
        "stopping",
        "stopped",
        "drive",
        "unsupported",
        "download",
        "offline",
        "exited",
        "storage",
        "checking_tor",
    ];
    let sizes = [
        (900., 640.),
        (980., 700.),
        (1024., 768.),
        (1280., 840.),
        (1440., 1000.),
    ];
    let mut rt = setup_runtime(sizes[0]);
    let mut issues = std::collections::BTreeSet::new();
    let mut clicks = 0;
    for round in 0..96 {
        let size = sizes[pick(sizes.len())];
        let stage = stages[if round < stages.len() {
            round
        } else if round % 4 == 0 {
            0
        } else {
            pick(stages.len())
        }];
        let lang = [Lang::En, Lang::De][pick(2)];
        let gb = [0, 49, 50, 999, 1000, 4000][pick(6)];
        let custom = pick(2) == 0 || stage == "drive";
        let path = format!(
            "/Volumes/{}/Kassiber Bitcoin Core",
            "A".repeat([8, 128, 255][pick(3)])
        );
        rt.set_viewport(size, 1.);
        rt.update(|a, _| {
            a.prefs.lang = lang;
            let ui = &mut a.onboarding;
            ui.step = 1;
            ui.node = Default::default();
            ui.node.setup = true;
            ui.node.next = a.clock + 3600.;
            ui.node.pruned = pick(2) == 0;
            ui.node.status = json!({"stage":stage,"background":pick(2)==0,"login_available":true,"available_gb":gb,"installed":pick(2)==0,
                "pruned":if stage=="drive" || pick(2)==0 {Some(ui.node.pruned)}else{None},
                "location_id":custom.then_some("test"),"data_dir":path,"percent":pick(101)});
        });
        for _ in 0..3 {
            rt.frame(1. / 60.);
        }
        let elements: Vec<_> = rt.elements().into_iter().filter(|e| !e.exiting).collect();
        for f in crate::checks::a11y_findings(&rt, &elements) {
            issues.insert(format!("{stage}: {f}"));
        }
        let visible = |key: &str| elements.iter().any(|e| e.key.as_deref() == Some(key));
        assert!(visible("onb-back"));

        assert_eq!(
            [
                "node-start",
                "node-risk",
                "onb-continue",
                "node-check-drive"
            ]
            .iter()
            .filter(|key| visible(key))
            .count(),
            1,
            "{stage}"
        );
        for e in &elements {
            let Some(key) = e.key.as_deref() else {
                continue;
            };
            let [x, y, w, h] = e.rect;
            if ![x, y, w, h].iter().all(|n| n.is_finite())
                || (key.starts_with("node-") && (x < 0. || x + w > size.0 + 1.))
            {
                issues.insert(format!("{stage}: {key} out of bounds"));
            }
            if matches!(
                key,
                "onb-back" | "onb-continue" | "node-start" | "node-risk" | "node-check-drive"
            ) && (y < 0. || y + h > size.1 + 1.)
            {
                issues.insert(format!("{stage}: {key} clipped"));
            }
        }
        if matches!(stage, "drive" | "unsupported")
            && ["node-start", "node-risk", "node-prune", "node-archive"]
                .iter()
                .any(|key| visible(key))
        {
            issues.insert(format!("{stage}: unusable setup controls"));
        }
        if stage == "idle" && size.1 >= 840. {
            for _ in 0..3 {
                let key = [
                    "node-tor-only",
                    "node-tor-source",
                    "node-prune",
                    "node-archive",
                    "node-more",
                    "node-keep",
                    "node-login",
                ][pick(7)];
                if !rt
                    .find(key)
                    .is_some_and(|(_, y)| y > 0. && y < size.1 - 100.)
                {
                    continue;
                }
                let n = &rt.state.onboarding.node;
                let before = (
                    n.direct,
                    n.existing_tor,
                    n.pruned,
                    n.keep_running,
                    n.sign_in,
                );
                click(&mut rt, key);
                let n = &rt.state.onboarding.node;
                let after = (
                    n.direct,
                    n.existing_tor,
                    n.pruned,
                    n.keep_running,
                    n.sign_in,
                );
                let mut expected = before;
                match key {
                    "node-tor-only" => {
                        expected.0 ^= true;
                        expected.4 = false;
                    }
                    "node-tor-source" => {
                        expected.1 ^= true;
                        expected.4 = false;
                    }
                    "node-keep" => expected.3 ^= true,
                    "node-login" => expected.4 ^= true,
                    // Radios set, the disclosure only opens.
                    "node-prune" => expected.2 = true,
                    "node-archive" => expected.2 = false,
                    _ => (),
                }
                if after != expected {
                    issues.insert(format!("{stage}: {key} did not toggle independently"));
                }
                clicks += 1;
            }
        }
        click(&mut rt, "onb-back");
        if rt.state.onboarding.step == 0 {
            click(&mut rt, "onb-continue");
            assert_eq!(
                rt.state.onboarding.step, 1,
                "round {round}: lost the node page"
            );
        }
    }
    assert!(clicks > 5);
    assert!(issues.is_empty(), "{issues:?}");
}

#[cfg(all(test, feature = "tooling"))]
#[test]
fn login_and_current_session_are_independent_and_back_does_not_stop_a_background_job() {
    let mut rt = setup_runtime((1280., 1000.));
    let ui = &mut rt.state.onboarding;
    ui.step = 1;
    ui.node.setup = true;
    ui.node.status = json!({"stage":"idle","login_available":true,"available_gb":1500});
    // How long Core runs sits behind "More options" before a start.
    assert!(rt.find("node-keep").is_none());
    click(&mut rt, "node-more");
    click(&mut rt, "node-keep");
    assert!(rt.state.onboarding.node.keep_running && !rt.state.onboarding.node.sign_in);
    click(&mut rt, "node-login");
    assert!(rt.state.onboarding.node.sign_in && rt.state.onboarding.node.keep_running);
    click(&mut rt, "node-tor-only");
    assert!(!rt.state.onboarding.node.sign_in && rt.state.onboarding.node.keep_running);
    assert!(rt.find("node-login").is_none());
    rt.update(|a, _| {
        super::node::preview(a, "syncing");
        a.onboarding.node.status["background"] = json!(true);
    });
    click(&mut rt, "onb-back");
    let ui = &rt.state.onboarding;
    assert!(!ui.node.setup && ui.form.core_ref.is_none());
    assert_eq!(ui.node.status["stage"], "syncing");
    assert_eq!(ui.step, 1);
}

#[cfg(all(test, feature = "tooling"))]
#[test]
fn reviewing_low_storage_is_local_and_changes_invalidate_the_warning() {
    let mut rt = setup_runtime((1280., 1000.));
    let ui = &mut rt.state.onboarding;
    ui.step = 1;
    ui.node.setup = true;
    ui.node.status = json!({"stage":"idle","login_available":true,"available_gb":49});
    click(&mut rt, "node-risk");
    assert!(rt.state.onboarding.node.warned);
    assert!(!super::node::in_progress(&rt.state.onboarding));
    click(&mut rt, "node-tor-only");
    assert!(rt.state.onboarding.node.direct && !rt.state.onboarding.node.warned);
    assert!(!super::node::in_progress(&rt.state.onboarding));
}
