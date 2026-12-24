//! Source of funds (`/source-of-funds`), Privacy mirror (`/privacy-mirror`), Key exposure
//! (`/key-exposure`) and Chain analysis (`/chain-analysis`).
//!
//! Registered in `main.rs` (view, poll, keys, scenes) and `app.rs` (state, replies) through the
//! functions below; everything else for this area lives under `src/provenance/`.
#![allow(unused_variables)]

pub mod chain;
pub mod key_exposure;
pub mod mirror;
mod trail;

use rune::{Cx, El, KeyEvent, Tx};

use crate::app::{App, Reply};
use crate::theme::Tk;

pub mod sof;

/// Use the actual scroll area after layout, accounting for docked panels
/// and the current sidebar when estimating the first frame.
fn content_width(app: &App, cx: &Cx<App>, tk: &Tk) -> f32 {
    let width = cx
        .layout_size("app-main")
        .map(|[w, _]| w)
        .filter(|w| *w > 0.)
        .unwrap_or_else(|| {
            let win = cx
                .layout_size("sh-root")
                .map_or(app.shell.window_w, |[w, _]| w);
            let win = if win > 0. { win } else { 1440. };
            let nav = if crate::shell::nav_folded(app, cx) {
                3.
            } else {
                16.
            };
            win - tk.r(nav)
                - crate::assistant::docked_width(app)
                - crate::txdetail::docked_width(app)
        });
    (width - 2. * tk.page_pad()).max(0.)
}

/// This area's UI state (`app.provenance`).
#[derive(Default)]
pub struct Ui {
    pub chain: chain::State,
    pub key_exposure: key_exposure::State,
    pub mirror: mirror::State,
    /// Source of funds (`/source-of-funds`).
    pub sof: sof::Sof,
}

/// Whether this area renders `path` (the route without its query).
pub fn owns(path: &str) -> bool {
    matches!(
        path,
        "/source-of-funds" | "/privacy-mirror" | "/key-exposure" | "/chain-analysis"
    )
}

/// The page for a route this area owns. Overlays (menus, dialogs, sheets) go into `layer`.
pub fn view(app: &App, cx: &mut Cx<App>, tk: &Tk, layer: &mut Vec<El>) -> El {
    match app.route.path() {
        "/chain-analysis" => chain::page::view(app, cx, tk, layer),
        mirror::ROUTE => mirror::view(app, cx, tk, layer),
        key_exposure::ROUTE => key_exposure::view(app, cx, tk, layer),
        p if p == sof::ROUTE => sof::page::view(app, cx, tk, layer),
        _ => crate::ui::not_found_page(app, tk),
    }
}

/// Every frame: start the reads the current route needs (local reads only), advance timers.
/// True when anything changed.
pub fn poll(app: &mut App, tx: &mut Tx) -> bool {
    let mut changed = chain::poll(app, tx);
    changed |= mirror::poll(app, tx);
    changed |= key_exposure::poll(app, tx);
    changed |= sof::poll(app, tx);
    changed
}

/// Every daemon reply; act only on this area's own request tags (`"provenance.…"`).
pub fn on_reply(app: &mut App, tag: &str, r: &Reply) {
    chain::on_reply(app, tag, r);
    mirror::on_reply(app, tag, r);
    key_exposure::on_reply(app, tag, r);
    sof::on_reply(app, tag, r);
}

/// Key presses before the shell sees them; true when handled.
pub fn on_key(app: &mut App, ev: &KeyEvent, tx: &mut Tx) -> bool {
    chain::on_key(app, ev, tx)
        || mirror::on_key(app, ev, tx)
        || key_exposure::on_key(app, ev, tx)
        || sof::on_key(app, ev, tx)
}

/// Headless runs: load what the current route needs before the first frame (block on the
/// daemon, as `transactions::prime` does). Called by the `route` scene after navigating.
pub fn prime(app: &mut App) {
    match app.route.path() {
        "/chain-analysis" => chain::prime(app),
        mirror::ROUTE => mirror::prime(app),
        key_exposure::ROUTE => key_exposure::prime(app),
        p if p == sof::ROUTE => sof::prime(app),
        _ => {}
    }
}

/// Named states for `--scene` (headless snapshots and the parity harness); prefix names with
/// `provenance-` (Key exposure's keep the page's own name, `key-exposure-`).
pub const SCENES: &[crate::app::Scene] = &[
    ("provenance-chain-default", |a| {
        chain::scenes::open(a, "/chain-analysis")
    }),
    ("provenance-chain-light", |a| {
        a.prefs.theme = crate::app::ThemeMode::Light;
        chain::scenes::open(a, "/chain-analysis");
    }),
    ("provenance-chain-de", |a| {
        a.prefs.lang = crate::i18n::Lang::De;
        chain::scenes::open(a, "/chain-analysis");
    }),
    ("provenance-chain-tools", chain::scenes::tools),
    ("provenance-chain-node", chain::scenes::node),
    ("provenance-chain-filters", chain::scenes::filters),
    ("provenance-chain-table", chain::scenes::table),
    ("provenance-chain-coverage", |a| {
        chain::scenes::tab(a, "coverage")
    }),
    ("provenance-chain-entropy", |a| {
        chain::scenes::tab(a, "entropy")
    }),
    ("provenance-chain-labels", |a| {
        chain::scenes::tab(a, "labels")
    }),
    ("provenance-chain-saved", chain::scenes::saved),
    ("provenance-chain-acquire", chain::scenes::acquire),
    ("provenance-chain-watch", chain::scenes::watch),
    ("provenance-chain-inbox", chain::scenes::inbox),
    ("provenance-chain-psbt", |a| {
        chain::scenes::open(a, "/chain-analysis?workspace=psbt")
    }),
    ("provenance-chain-datasets", |a| {
        chain::scenes::open(a, "/chain-analysis?workspace=datasets")
    }),
    // A staged file (synthetic): the manifest fields with More options open.
    ("provenance-chain-datasets-staged", |a| {
        chain::scenes::open(a, "/chain-analysis?workspace=datasets");
        let d = &mut a.provenance.chain.datasets;
        d.source = Some(serde_json::json!({
            "source_token": "scene-token",
            "filename": "labels.csv",
            "size_bytes": 2048
        }));
        d.more = true;
    }),
    ("provenance-chain-trace", |a| {
        chain::scenes::open(
            a,
            &format!("/chain-analysis?subject={}", chain::scenes::ANCHOR_TXID),
        )
    }),
    ("provenance-chain-empty", |a| {
        chain::scenes::open(a, "/chain-analysis?mode=trace")
    }),
    // A saved export's notice with its × (synthetic: nothing is written).
    ("provenance-chain-notice", |a| {
        chain::scenes::open(a, "/chain-analysis");
        a.provenance.chain.notice = Some(crate::i18n::t("chainAnalysis:exportSaved"));
    }),
    // Privacy Mirror (src/provenance/mirror/scenes.rs).
    ("provenance-mirror-default", mirror::scenes::open),
    ("provenance-mirror-partial", mirror::scenes::partial),
    ("provenance-mirror-origins", mirror::scenes::origins),
    ("provenance-mirror-origins-hidden", |a| {
        mirror::scenes::origins(a);
        a.prefs.privacy = crate::app::Privacy::HideAmounts;
    }),
    ("provenance-mirror-light", mirror::scenes::light),
    ("provenance-mirror-de", mirror::scenes::german),
    ("provenance-mirror-narrow", mirror::scenes::open),
    ("provenance-mirror-chat", mirror::scenes::chat),
    ("provenance-mirror-private", |a| {
        mirror::scenes::attention(a);
        a.prefs.privacy = crate::app::Privacy::HideAll;
    }),
    ("provenance-mirror-attention", mirror::scenes::attention),
    ("provenance-mirror-context", |a| {
        mirror::scenes::with_open(a, &["context"])
    }),
    ("provenance-mirror-basis", mirror::scenes::basis),
    ("provenance-mirror-coverage", |a| {
        mirror::scenes::with_open(a, &["coverage"])
    }),
    ("provenance-mirror-entropy", |a| {
        mirror::scenes::with_open(a, &["coverage", "entropy", "assumptions"]);
        a.provenance.mirror.reveal = Some("pm-assumptions-summary".into());
    }),
    ("provenance-mirror-all", |a| {
        mirror::scenes::attention(a);
        for k in ["context", "coverage", "entropy", "assumptions"] {
            a.provenance.mirror.open.insert(k.into());
        }
        a.provenance.mirror.reveal = Some("pm-assumptions-summary".into());
    }),
    ("provenance-mirror-loading", mirror::scenes::loading),
    ("provenance-mirror-error", mirror::scenes::error),
    ("provenance-mirror-refreshing", mirror::scenes::refreshing),
    (
        "provenance-mirror-refresh-error",
        mirror::scenes::refresh_error,
    ),
    ("provenance-mirror-empty", mirror::scenes::empty),
    ("provenance-mirror-nothing", mirror::scenes::nothing_found),
    ("provenance-mirror-trail", mirror::scenes::trail),
    ("provenance-mirror-script", mirror::scenes::script),
    ("provenance-mirror-drill", mirror::scenes::drill),
    // Key exposure (src/provenance/key_exposure/scenes.rs).
    ("key-exposure-default", key_exposure::scenes::with_rows),
    ("key-exposure-light", key_exposure::scenes::light),
    ("key-exposure-de", key_exposure::scenes::german),
    ("key-exposure-narrow", key_exposure::scenes::with_rows),
    ("key-exposure-loading", key_exposure::scenes::loading),
    ("key-exposure-error", key_exposure::scenes::error),
    ("key-exposure-empty", key_exposure::scenes::empty),
    ("key-exposure-filtered", key_exposure::scenes::filtered),
    ("key-exposure-expanded", key_exposure::scenes::expanded),
    ("key-exposure-why", key_exposure::scenes::why),
    ("key-exposure-picked", key_exposure::scenes::picked),
    (
        "key-exposure-taproot-hidden",
        key_exposure::scenes::taproot_hidden,
    ),
    ("key-exposure-with-empty", key_exposure::scenes::with_empty),
    ("key-exposure-portfolio", key_exposure::scenes::portfolio),
    ("key-exposure-many", key_exposure::scenes::many),
];

/// Source of funds' scenes (registered beside `SCENES` in main.rs).
pub const SOF_SCENES: &[crate::app::Scene] = sof::scenes::SCENES;
