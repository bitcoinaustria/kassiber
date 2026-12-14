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
    let f = &mut a.onboarding.form;
    f.backend_mode = Some(BackendMode::Custom);
    f.backend_kind = BackendKind::Electrum;
    f.backend_name = TextEdit::new("");
    f.backend_host = TextEdit::new("");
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
    f.passphrase = TextEdit::new("correct horse battery staple");
    f.confirm = TextEdit::new("correct horse battery staple");
    f.recovery_ack = true;
}

/// Review after the plaintext path (what the parity recipe can type: no passphrase).
fn review_plain(a: &mut App) {
    setup_at(a, 4);
    let f = &mut a.onboarding.form;
    f.backend_mode = Some(BackendMode::Default);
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
}

/// SYNTHETIC: [`import_long`] unlocked: a book with a long unbroken name and two profiles
/// whose names differ only at the end (nothing is opened; the books are placeholders).
fn import_long_unlocked(a: &mut App) {
    import_long(a);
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

pub static SCENES: &[crate::app::Scene] = &[
    ("onboarding-start", welcome),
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
        a.onboarding.migrate_open = true;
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
