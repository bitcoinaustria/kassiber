//! The add / edit sync-backend dialog (SyncBackendSettingsModal.tsx): connection type, preset
//! or custom endpoint, Electrum host/port, Silent Payments, privacy posture and ownership,
//! Core Lightning access, TLS and proxy options, LND TLS, authentication, the connection test
//! and its log, Delete / Cancel / Save.
//!
//! "Test connection" (and Save of an untested endpoint, which tests first) contacts the
//! endpoint: it runs only from those presses.

mod rpc;

use crate::core_rpc;
use crate::onboarding::model::electrum_url;
use rune::{Color, El, TextEdit, col, row, text};
use serde_json::{Value, json};

use super::controls::{
    PressIf, disclosure, emerald, group, input_with_change, labelled, muted, opt, select, srow,
    switch,
};
use super::model::{self, Backend, Net, Owner, Posture, Proxy};
use super::{certtrust, send};
use crate::app::{App, Reply, Ticket, ToastTone};
use crate::i18n::{t, tr};
use crate::theme::Tk;
use crate::ui::button::{Size, Variant, button};

pub struct Preset {
    pub id: &'static str,
    pub name: &'static str,
    pub url: &'static str,
    pub protocol: &'static str,
    pub label: &'static str,
    pub provider: Option<&'static str>,
    pub public: bool,
    /// The network the endpoint serves (`main`, `test`, `testnet4`, `signet`, `liquidv1`). The public
    /// server list shows only the presets for the book's network.
    pub network: &'static str,
    /// Setup offers it in place of Bitcoin Austria's built-in pair ([`setup_servers`]).
    pub in_setup: bool,
}

impl Preset {
    const fn in_setup(self) -> Self {
        Self {
            in_setup: true,
            ..self
        }
    }
}

pub struct Type {
    pub id: &'static str,
    pub label: &'static str,
    pub net_kind: Net,
    pub desc_key: &'static str,
    pub subtitle_key: &'static str,
    pub presets: &'static [Preset],
}

const fn p(
    id: &'static str,
    name: &'static str,
    url: &'static str,
    protocol: &'static str,
    label: &'static str,
    provider: Option<&'static str>,
    public: bool,
) -> Preset {
    Preset {
        id,
        name,
        url,
        protocol,
        label,
        provider,
        public,
        network: "main",
        in_setup: false,
    }
}

/// A public Electrum server preset on `network`.
const fn electrum(
    id: &'static str,
    name: &'static str,
    url: &'static str,
    provider: &'static str,
    network: &'static str,
) -> Preset {
    Preset {
        id,
        name,
        url,
        protocol: "electrum",
        label: "Electrum / Fulcrum",
        provider: Some(provider),
        public: true,
        network,
        in_setup: false,
    }
}

/// `p` on Liquid mainnet.
const fn lq(preset: Preset) -> Preset {
    Preset {
        network: "liquidv1",
        ..preset
    }
}

pub static TYPES: [Type; 4] = [
    Type {
        id: "bitcoin",
        label: "Bitcoin",
        net_kind: Net::Btc,
        desc_key: "settings:backendModal.network.bitcoinDesc",
        subtitle_key: "settings:backendModal.network.bitcoinSubtitle",
        presets: &[
            p(
                "electrum",
                "Bitcoin Austria Fulcrum",
                "ssl://index.bitcoin-austria.at:50002",
                "electrum",
                "Electrum / Fulcrum",
                Some("Bitcoin Austria"),
                true,
            ),
            electrum(
                "electrum-blockstream",
                "Blockstream Electrum",
                "ssl://electrum.blockstream.info:50002",
                "Blockstream",
                "main",
            )
            .in_setup(),
            electrum(
                "electrum-emzy",
                "Emzy Electrum",
                "ssl://electrum.emzy.de:50002",
                "Emzy",
                "main",
            )
            .in_setup(),
            electrum(
                "fulcrum-sethforprivacy",
                "Seth for Privacy Fulcrum",
                "ssl://fulcrum.sethforprivacy.com:50002",
                "Seth for Privacy",
                "main",
            ),
            electrum(
                "electrum-luke",
                "bitcoin.lu.ke Electrum",
                "ssl://bitcoin.lu.ke:50002",
                "bitcoin.lu.ke",
                "main",
            ),
            electrum(
                "electrum-bitaroo",
                "Bitaroo Electrum",
                "ssl://electrum.bitaroo.net:50002",
                "Bitaroo",
                "main",
            ),
            // c3-soft also serves Electrum over WebSocket (wss://…:57004), which the client
            // does not speak; this is its TLS port.
            electrum(
                "electrum-c3soft",
                "c3-soft Electrum",
                "ssl://blackie.c3-soft.com:57002",
                "c3-soft",
                "main",
            ),
            // The book network `test` is testnet3.
            electrum(
                "electrum-blockstream-testnet3",
                "Blockstream Electrum (testnet3)",
                "ssl://electrum.blockstream.info:60002",
                "Blockstream",
                "test",
            ),
            electrum(
                "electrum-aranguren-testnet3",
                "aranguren.org Electrum (testnet3)",
                "ssl://testnet.aranguren.org:51002",
                "aranguren.org",
                "test",
            ),
            electrum(
                "electrum-c3soft-testnet3",
                "c3-soft Electrum (testnet3)",
                "ssl://blackie.c3-soft.com:57006",
                "c3-soft",
                "test",
            ),
            // Testnet4 is its own book network: a testnet3 wallet cannot sync from it.
            electrum(
                "electrum-mempool-testnet4",
                "mempool.space Electrum (testnet4)",
                "ssl://mempool.space:40002",
                "mempool.space",
                "testnet4",
            ),
            // Mutinynet (a custom signet on the signet genesis) is left out while its
            // certificate is expired.
            electrum(
                "electrum-mempool-signet",
                "mempool.space Electrum (signet)",
                "ssl://mempool.space:60602",
                "mempool.space",
                "signet",
            ),
            p(
                "mempool",
                "mempool",
                "https://mempool.bitcoin-austria.at/api",
                "esplora",
                "Explorer API",
                Some("mempool.bitcoin-austria.at"),
                true,
            ),
            p(
                "esplora-mempool-space",
                "mempool.space Explorer API",
                "https://mempool.space/api",
                "esplora",
                "Explorer API",
                Some("mempool.space"),
                true,
            )
            .in_setup(),
            p(
                "esplora-blockstream",
                "Blockstream Explorer API",
                "https://blockstream.info/api",
                "esplora",
                "Explorer API",
                Some("Blockstream"),
                true,
            )
            .in_setup(),
            p(
                "core",
                "Bitcoin Core RPC",
                "http://127.0.0.1:8332",
                "bitcoinrpc",
                "Bitcoin Core RPC",
                None,
                false,
            ),
            p(
                "btcpay",
                "BTCPay Server",
                "https://btcpay.example.com",
                "btcpay",
                "BTCPay",
                None,
                false,
            ),
        ],
    },
    Type {
        id: "coreln",
        label: "Core-LN",
        net_kind: Net::Ln,
        desc_key: "settings:backendModal.network.corelnDesc",
        subtitle_key: "settings:backendModal.network.corelnSubtitle",
        presets: &[p(
            "core-lightning",
            "Core Lightning read-only",
            "cln://local",
            "coreln",
            "Local RPC",
            None,
            true,
        )],
    },
    Type {
        id: "liquid",
        label: "Liquid",
        net_kind: Net::Liquid,
        desc_key: "settings:backendModal.network.liquidDesc",
        subtitle_key: "settings:backendModal.network.liquidSubtitle",
        presets: &[
            lq(p(
                "liquid-bullbitcoin",
                "BullBitcoin Liquid Electrum",
                "ssl://les.bullbitcoin.com:995",
                "electrum",
                "Electrum / Fulcrum",
                Some("BullBitcoin"),
                true,
            )),
            lq(p(
                "liquid-blockstream",
                "Blockstream Liquid Electrum",
                "ssl://blockstream.info:995",
                "electrum",
                "Electrum / Fulcrum",
                Some("Blockstream"),
                true,
            )),
            lq(p(
                "liquid-network",
                "Liquid Network",
                "https://liquid.network/api",
                "liquid-esplora",
                "Explorer API",
                Some("Liquid Network"),
                false,
            )),
        ],
    },
    Type {
        id: "lnd",
        label: "LND",
        net_kind: Net::Ln,
        desc_key: "settings:backendModal.network.lndDesc",
        subtitle_key: "settings:backendModal.network.lndSubtitle",
        presets: &[p(
            "lnd",
            "LND",
            "https://127.0.0.1:8080",
            "lnd",
            "LND REST",
            None,
            true,
        )],
    },
];

fn ty(id: &str) -> &'static Type {
    TYPES.iter().find(|x| x.id == id).unwrap_or(&TYPES[0])
}

/// The public mainnet Bitcoin servers setup offers in place of Bitcoin Austria's built-in pair,
/// in catalog order. Settings lists every preset.
pub fn setup_servers() -> Vec<&'static Preset> {
    TYPES[0].presets.iter().filter(|p| p.in_setup).collect()
}

/// A server [`setup_servers`] offers, by preset id.
pub fn setup_server(id: &str) -> Option<&'static Preset> {
    setup_servers().into_iter().find(|p| p.id == id)
}

fn public_presets(tp: &Type) -> Vec<&'static Preset> {
    tp.presets.iter().filter(|p| p.public).collect()
}

/// The public presets offered for `network`. Lightning presets are local templates that
/// serve any network.
fn presets_on(tp: &Type, network: &str) -> Vec<&'static Preset> {
    tp.presets
        .iter()
        .filter(|p| p.public && (tp.net_kind == Net::Ln || p.network == network))
        .collect()
}

/// One preset per endpoint type, in table order: the custom source's endpoint-type choice.
fn endpoint_types(tp: &Type) -> Vec<&'static Preset> {
    let mut seen: Vec<&str> = vec![];
    tp.presets
        .iter()
        .filter(|p| {
            let first = !seen.contains(&p.protocol);
            seen.push(p.protocol);
            first
        })
        .collect()
}

/// The chain a backend of `tp` serves, and the book's binding domain for it.
fn chain_domain(app: &App, tp: &Type) -> (String, Option<Value>) {
    let chain = app
        .settings
        .backend
        .initial
        .as_ref()
        .and_then(|b| b.chain.clone())
        .unwrap_or_else(|| {
            if tp.net_kind == Net::Liquid {
                "liquid"
            } else {
                "bitcoin"
            }
            .into()
        });
    let domain = app
        .read("ui.networks.binding")
        .and_then(|s| s["domains"].as_array())
        .and_then(|d| {
            d.iter()
                .find(|x| x["chain"].as_str() == Some(chain.as_str()))
                .cloned()
        });
    (chain, domain)
}

/// The network the backend serves: an existing backend's own, else the book's bound network
/// for the chain, else mainnet.
fn network_for(app: &App, tp: &Type, domain: Option<&Value>) -> String {
    app.settings
        .backend
        .initial
        .as_ref()
        .and_then(|b| b.network.clone())
        .or_else(|| domain.and_then(|d| d["network"].as_str().map(str::to_owned)))
        .unwrap_or_else(|| {
            if tp.net_kind == Net::Liquid {
                "liquidv1"
            } else {
                "main"
            }
            .into()
        })
}

/// `scopedBackendTypes`.
fn scoped(initial: Option<&str>) -> Vec<&'static Type> {
    match initial {
        Some("bitcoin") => vec![&TYPES[0]],
        Some("liquid") => vec![&TYPES[2]],
        Some("coreln") | Some("lnd") => vec![&TYPES[1], &TYPES[3]],
        _ => TYPES.iter().collect(),
    }
}

/// `backendTypeIdForSettingsBackend`.
fn type_for(b: &Backend) -> &'static str {
    let kind = b
        .kind
        .as_deref()
        .unwrap_or("")
        .to_lowercase()
        .replace('-', "");
    if kind == "coreln" {
        return "coreln";
    }
    if kind == "lnd" {
        return "lnd";
    }
    let id = b.id.trim().to_lowercase();
    if (id == "liquid" || id == "liquid-blockstream")
        && (kind.is_empty() || kind == "electrum" || kind == "esplora" || kind == "liquidesplora")
    {
        return "liquid";
    }
    match b.net_kind {
        Net::Liquid => "liquid",
        Net::Btc => "bitcoin",
        _ if kind == "liquidesplora" => "liquid",
        _ => "bitcoin",
    }
}

/// The **Wallets at once** choice that keeps the daemon's per-host default.
const PARALLEL_AUTO: &str = "auto";
/// The daemon's bound for `parallel_wallets` (`kassiber_setup::backends::MAX_PARALLEL_WALLETS`);
/// it refuses a larger value on save.
const PARALLEL_MAX: u32 = 21;

#[derive(Default)]
pub struct BackendForm {
    pub open: bool,
    /// Only this editor's successful save can resume the Liquid wallet that opened it.
    pub(crate) return_to_liquid_wallet: bool,
    pub credentials_only: bool,
    pub(super) rpc: rpc::Discovery,
    pub initial: Option<Backend>,
    pub initial_type: Option<&'static str>,
    pub type_id: &'static str,
    pub source: &'static str,
    pub preset: String,
    pub name: TextEdit,
    pub url: TextEdit,
    pub auth: String,
    pub auth_val: TextEdit,
    pub auth_val2: TextEdit,
    pub e_host: TextEdit,
    pub e_port: TextEdit,
    pub e_ssl: bool,
    pub trust_ssl: bool,
    pub owner: Option<Owner>,
    pub certificate: TextEdit,
    pub sp: bool,
    pub sp_file: TextEdit,
    pub sp_path: TextEdit,
    pub use_proxy: bool,
    pub proxy_host: TextEdit,
    pub proxy_port: TextEdit,
    pub ln_cli: TextEdit,
    pub ln_dir: TextEdit,
    pub rpc_file: TextEdit,
    /// `parallel_wallets`: "auto" or a whole number from 1 to 21.
    pub parallel: String,
    /// "idle" | "testing" | "ok" | "fail".
    pub test: &'static str,
    pub test_log: String,
    pub core_health: Option<Value>,
    core_certificate: Option<core_rpc::CertificateFailure>,
    pub test_details: bool,
    pub save_error: Option<&'static str>,
    pub saving: bool,
    /// The backend Save is waiting to write once its test passes.
    pub save_after_test: bool,
    pub deleting: Option<String>,
    pub(super) test_run: Option<(Ticket, String)>,
    pub(super) save_ticket: Option<Ticket>,
    /// The "Ask this backend" card of a saved Bitcoin backend.
    pub node: super::nodecard::Node,
    /// The certificate trust dialog over the page: an edited TLS backend, or a new one whose
    /// connection test failed on its certificate.
    pub cert: certtrust::Trust,
    /// A new backend's certificate trusted from this form, bound to the endpoint it was reviewed
    /// for: editing the kind, URL or proxy drops it (and the form's certificate, if it still
    /// names the pin), so the pin never reaches a server nobody reviewed it for.
    pub pinned: Option<Pinned>,
}

pub(super) struct SaveRun {
    core: Option<crate::core_status::Selection>,
    ticket: Ticket,
    /// A Core Lightning wallet belongs to the submitted backend, even if the form reopens.
    pending_wallet: Option<Value>,
}

/// A pin trusted from the Add backend form.
#[derive(Clone, Debug, PartialEq)]
pub struct Pinned {
    pub path: String,
    pub fingerprint: String,
    /// The kind, URL and proxy it was reviewed and confirmed for.
    pub endpoint: certtrust::Candidate,
}

/// The trust dialog's home on this page.
pub static CERT_HOST: certtrust::Host = certtrust::Host {
    key: "set-cert",
    get: |a| &a.settings.backend.cert,
    get_mut: |a| &mut a.settings.backend.cert,
    fetch_tag: "settings.cert_fetch",
    trust_tag: "settings.cert_trust",
    trigger: "set-be-cert-check",
    on_trusted: cert_trusted,
    candidate: |a| candidate(a, &derive(a)),
};

/// The new backend this form describes, when its certificate can be trusted before it is saved:
/// TLS (Electrum `ssl://`, or a custom `https://` Explorer API / Core RPC whose certificate
/// setting the test uses), with verification on. Its kind, URL and proxy only.
fn candidate(app: &App, d: &Derived) -> Option<certtrust::Candidate> {
    let f = &app.settings.backend;
    if d.editing || d.blocked || f.trust_ssl || d.proxy_incomplete {
        return None;
    }
    let tls = (d.is_electrum && f.e_ssl) || d.http_tls;
    (tls && certtrust::can_trust(Some(&d.kind), Some(&d.effective_url))).then(|| {
        certtrust::Candidate {
            kind: d.kind.clone(),
            url: d.effective_url.clone(),
            proxy: d.proxy_value.clone(),
        }
    })
}

/// A confirmed trust: the daemon switched the backend's `certificate` to the pin and turned
/// `insecure` off. Keep the form in step, so a later Save neither drops the pin nor turns
/// verification off again; values the user had not edited stay "unchanged" for the leave prompt.
fn cert_trusted(app: &mut App, p: &certtrust::Presented) {
    if app.settings.backend.initial.is_none() {
        new_cert_trusted(app, p);
        return;
    }
    let before = super::subpage::snapshot(app);
    let f = &mut app.settings.backend;
    if let Some(path) = &p.certificate {
        f.certificate = te(path);
    }
    f.trust_ssl = false;
    reset_test(f);
    super::subpage::adopt(app, before);
    // `ui.backends.certificate.trust` invalidates the backend lists and status.
    super::refresh_backends(app);
    send(app, "status", Value::Null, "settings.status");
}

/// A confirmed trust for the new backend this form describes: the daemon wrote the pin and saved
/// nothing. The form takes the pin as its certificate, provided it still describes the server the
/// certificate was reviewed for, and runs its connection test again with it; Save then stores it.
fn new_cert_trusted(app: &mut App, p: &certtrust::Presented) {
    let Some(reviewed) = app.settings.backend.cert.candidate.clone() else {
        return;
    };
    let Some(path) = p.certificate.clone() else {
        return;
    };
    if !app.settings.backend.open || candidate(app, &derive(app)).as_ref() != Some(&reviewed) {
        return;
    }
    let f = &mut app.settings.backend;
    f.certificate = te(&path);
    f.trust_ssl = false;
    f.pinned = Some(Pinned {
        path,
        fingerprint: p.fingerprint.clone(),
        endpoint: reviewed,
    });
    reset_test(f);
    test_connection(app);
}

/// The form's endpoint as a pin is bound to it (kind, URL, proxy).
fn endpoint(d: &Derived) -> certtrust::Candidate {
    certtrust::Candidate {
        kind: d.kind.clone(),
        url: d.effective_url.clone(),
        proxy: d.proxy_value.clone(),
    }
}

/// Drops a pin trusted from this form once the form no longer describes the endpoint it was
/// confirmed for (or no longer names it): the form's certificate goes with it, and the last
/// test says nothing about the new values. Run every frame and before a test or save.
fn drop_stale_pin(app: &mut App) -> bool {
    let d = derive(app);
    let f = &mut app.settings.backend;
    let Some(pin) = &f.pinned else {
        return false;
    };
    let names_pin = f.certificate.text.trim() == pin.path;
    if names_pin && endpoint(&d) == pin.endpoint {
        return false;
    }
    if names_pin {
        f.certificate = te("");
        reset_test(f);
    }
    f.pinned = None;
    true
}

/// What the certificate row says about the form (`certificateTrustAvailable`,
/// `certificateTrustUnsaved`, `testCertificateFailure`, `testCertificateProblem`).
struct CertRow {
    available: bool,
    unsaved: bool,
    failure: Option<certtrust::Problem>,
    problem: Option<certtrust::Problem>,
    /// A new backend whose test failed on its certificate: trust it before saving.
    candidate: bool,
    /// The last test reached a server whose certificate expired; trust cannot help.
    expired: bool,
    /// The fingerprint of a certificate trusted from this new form and still in use.
    pinned: Option<String>,
}

fn cert_row(app: &App, d: &Derived) -> CertRow {
    let f = &app.settings.backend;
    let available = f
        .initial
        .as_ref()
        .is_some_and(|b| certtrust::can_trust(b.kind.as_deref(), Some(&b.url)));
    // Trust reaches the saved URL and proxy; with unsaved edits the form's test says nothing
    // about that endpoint.
    let saved_url = f
        .initial
        .as_ref()
        .map(|b| {
            if d.is_electrum {
                let (h, p, ssl) = parse_electrum(&b.url);
                electrum_url(&h, &p, ssl)
            } else {
                b.url.trim().to_owned()
            }
        })
        .unwrap_or_default();
    let saved_proxy = f
        .initial
        .as_ref()
        .and_then(|b| b.proxy.clone().flatten())
        .map(|p| format!("{}:{}", p.host, p.port))
        .unwrap_or_default();
    let unsaved = available
        && (d.effective_url.trim().to_lowercase() != saved_url.to_lowercase()
            || d.proxy_value.clone().unwrap_or_default() != saved_proxy);
    let (failure, expired) = if f.test != "fail" {
        (None, false)
    } else if d.is_rpc {
        match f.core_certificate {
            Some(core_rpc::CertificateFailure::Review(problem)) => (Some(problem), false),
            Some(core_rpc::CertificateFailure::Expired) => (None, true),
            None => (None, false),
        }
    } else {
        (
            certtrust::problem_from_text(Some(&f.test_log)),
            certtrust::expired_from_text(Some(&f.test_log)),
        )
    };
    // Offered from a failed test only: nothing about a new form reaches a server before the
    // user presses Test or Save, and then only that test.
    let candidate = f.initial.is_none() && failure.is_some() && candidate(app, d).is_some();
    let pinned = f
        .pinned
        .as_ref()
        .filter(|pin| {
            f.initial.is_none()
                && f.certificate.text.trim() == pin.path
                && endpoint(d) == pin.endpoint
        })
        .map(|pin| pin.fingerprint.clone());
    CertRow {
        available,
        unsaved,
        failure,
        problem: if unsaved { None } else { failure },
        candidate,
        expired,
        pinned,
    }
}

fn te(s: &str) -> TextEdit {
    TextEdit::new(s)
}

fn parse_electrum(raw: &str) -> (String, String, bool) {
    let cand = if raw.contains("://") {
        raw.to_owned()
    } else {
        format!("ssl://{raw}")
    };
    match model::Url::parse(&cand) {
        Some(u) => {
            let ssl = u.scheme != "tcp";
            let port = if u.port.is_empty() {
                if ssl { "50002" } else { "50001" }.to_owned()
            } else {
                u.port.clone()
            };
            (u.host, port, ssl)
        }
        None => (String::new(), "50002".into(), true),
    }
}

fn reset_test(f: &mut BackendForm) {
    if f.test_run.take().is_some() && f.save_after_test {
        f.save_after_test = false;
        f.saving = false;
    }
    f.test = "idle";
    f.test_details = false;
    f.save_error = None;
    f.test_log.clear();
    f.core_health = None;
    f.core_certificate = None;
}

fn choose_auth(f: &mut BackendForm, mode: &str) {
    if f.auth != mode {
        // A password or token must never become visible in another mode's path field.
        rpc::changed(f);
        f.auth = mode.to_owned();
        f.auth_val = te("");
        f.auth_val2 = te("");
    }
}

pub fn open_edit(app: &mut App, b: &Backend) {
    edit(app, b, false);
}

/// Open the saved node from setup without reporting an untested endpoint as connected.
pub(crate) fn open_rpc_credentials(app: &mut App, b: &Backend) {
    edit(app, b, true);
}

fn edit(app: &mut App, b: &Backend, credentials: bool) {
    let tp = ty(type_for(b));
    // A Core URL can coincide with a public explorer preset. An edited
    // backend keeps its saved protocol and its login checks.
    let preset = tp
        .presets
        .iter()
        .find(|p| p.url == b.url && b.kind.as_deref().is_none_or(|kind| p.protocol == kind))
        .or_else(|| {
            if b.kind.as_deref() != Some("bitcoinrpc")
                && (b.url.to_lowercase().starts_with("ssl://")
                    || b.url.to_lowercase().starts_with("tcp://"))
            {
                tp.presets.iter().find(|p| p.protocol == "electrum")
            } else {
                None
            }
        });
    let (h, port, ssl) = parse_electrum(&b.url);
    let direct = core_rpc::direct(&b.url, matches!(b.proxy, Some(Some(_))));
    let needs_rpc_login = b.kind.as_deref() == Some("bitcoinrpc")
        && !matches!(b.auth.as_str(), "basic" | "cookiefile");
    app.settings.backend = BackendForm {
        open: true,
        initial: Some(b.clone()),
        credentials_only: credentials,
        initial_type: None,
        type_id: tp.id,
        source: "custom",
        preset: preset
            .map(|p| p.id.to_owned())
            .unwrap_or_else(|| "custom".into()),
        name: te(b.edit_name()),
        url: te(&b.url),
        auth: if needs_rpc_login {
            if direct {
                "cookiefile".into()
            } else {
                "basic".into()
            }
        } else {
            b.auth.clone()
        },
        ln_cli: te(b.lightning_cli.as_deref().unwrap_or("")),
        ln_dir: te(b
            .lightning_dir
            .as_deref()
            .filter(|d| *d != model::CLN_SENTINEL_LIGHTNING_DIR)
            .unwrap_or("")),
        rpc_file: te(b
            .rpc_file
            .as_deref()
            .filter(|d| *d != model::CLN_SENTINEL_RPC_FILE)
            .unwrap_or("")),
        e_host: te(&h),
        e_port: te(&port),
        e_ssl: ssl,
        trust_ssl: b.trust_ssl.unwrap_or(false),
        owner: Some(
            b.infrastructure_owner
                .unwrap_or_else(|| model::inferred_owner(&b.url)),
        ),
        certificate: te(b.certificate.as_deref().unwrap_or("")),
        sp: b.silent_payments == Some(true),
        use_proxy: matches!(b.proxy, Some(Some(_))),
        proxy_host: te(b
            .proxy
            .clone()
            .flatten()
            .map(|p| p.host)
            .as_deref()
            .unwrap_or("")),
        proxy_port: te(b
            .proxy
            .clone()
            .flatten()
            .map(|p| p.port)
            .as_deref()
            .unwrap_or("")),
        parallel: b
            .parallel_wallets
            .map_or_else(|| PARALLEL_AUTO.to_owned(), |n| n.to_string()),
        test: if b.on && !credentials && b.kind.as_deref() != Some("bitcoinrpc") {
            "ok"
        } else {
            "idle"
        },
        ..BackendForm::default()
    };
    if needs_rpc_login && app.settings.backend.auth == "cookiefile" {
        let (_, domain) = chain_domain(app, tp);
        let network = network_for(app, tp, domain.as_ref());
        rpc::defaults(&mut app.settings.backend, &network);
        rpc::find(app);
    }
    let trigger = if super::current(app) == super::PRIVACY {
        format!("set-privacy-edit-{}", b.id)
    } else {
        format!("set-edit-{}", b.id)
    };
    super::subpage::opened(app, super::subpage::Kind::Backend, Some(trigger));
}

pub fn open_add(app: &mut App, initial_type: Option<&'static str>) {
    let types = scoped(initial_type);
    let tp = types
        .iter()
        .find(|x| Some(x.id) == initial_type)
        .copied()
        .unwrap_or(types[0]);
    app.settings.backend = BackendForm {
        open: true,
        initial_type,
        test: "idle",
        ..BackendForm::default()
    };
    pick_type(app, tp.id);
    // The book's network binding decides which networks a new backend may serve.
    send(
        app,
        "ui.networks.binding",
        json!({}),
        "settings.backend_scope",
    );
    let layer = match initial_type {
        Some("liquid") => "liquid",
        Some("lnd") | Some("coreln") => "lightning",
        _ => "bitcoin",
    };
    super::subpage::opened(
        app,
        super::subpage::Kind::Backend,
        Some(format!("set-add-{layer}")),
    );
}

/// The add form for a server the user runs, not one from the list of public ones.
pub fn open_add_own(app: &mut App, initial_type: &'static str) {
    open_add(app, Some(initial_type));
    set_source(app, "custom");
    app.settings.backend.owner = Some(Owner::Mine);
    super::subpage::rebase(app);
}

/// Switches a new backend between the public servers and one of the user's own.
fn set_source(app: &mut App, source: &str) {
    let f = &mut app.settings.backend;
    f.source = if source == "custom" {
        "custom"
    } else {
        "preset"
    };
    // The custom endpoint-type choice lists one preset per protocol.
    if let Some(p) = preset(f).filter(|_| f.source == "custom")
        && let Some(first) = endpoint_types(ty(f.type_id))
            .into_iter()
            .find(|t| t.protocol == p.protocol)
    {
        f.preset = first.id.into();
    }
    apply_preset(app);
}

/// `onPickType` plus the preset effect for a new backend.
fn pick_type(app: &mut App, id: &'static str) {
    let f = &mut app.settings.backend;
    f.type_id = id;
    f.test_log.clear();
    f.core_health = None;
    f.core_certificate = None;
    if f.initial.is_some() {
        f.preset = "custom".into();
        return;
    }
    let tp = ty(id);
    f.source = if tp.net_kind == Net::Ln {
        "custom"
    } else {
        "preset"
    };
    let (_, domain) = chain_domain(app, tp);
    let network = network_for(app, tp, domain.as_ref());
    let offered = presets_on(tp, &network);
    let f = &mut app.settings.backend;
    // No public server for this network: keep the type's first endpoint type, which the
    // dialog shows as blocked until the source is custom.
    f.preset = offered
        .first()
        .or(endpoint_types(tp).first())
        .map(|p| p.id.to_owned())
        .unwrap_or_else(|| "custom".into());
    f.e_host = te("index.bitcoin-austria.at");
    f.e_port = te("50002");
    f.e_ssl = true;
    if let Some(p) = offered.first().filter(|p| p.protocol == "electrum") {
        let (h, port, ssl) = parse_electrum(p.url);
        f.e_host = te(&h);
        f.e_port = te(&port);
        f.e_ssl = ssl;
    }
    apply_preset(app);
}

fn preset(f: &BackendForm) -> Option<&'static Preset> {
    if f.preset == "custom" {
        None
    } else {
        ty(f.type_id).presets.iter().find(|p| p.id == f.preset)
    }
}

/// The preset effect: a new backend takes the preset's endpoint (or a blank custom one).
pub(super) fn apply_preset(app: &mut App) {
    let f = &mut app.settings.backend;
    if f.initial.is_some() {
        return;
    }
    let tp = ty(f.type_id);
    match preset(f) {
        Some(p) => {
            if f.source == "preset" || tp.net_kind == Net::Ln {
                f.url = te(p.url);
                f.name = te(p.name);
            } else {
                let name = match tp.net_kind {
                    Net::Liquid => t("settings:backendModal.customNameLiquid"),
                    Net::Btc if p.protocol == "bitcoinrpc" => "Bitcoin Core".to_owned(),
                    Net::Btc => t("settings:backendModal.customNameBitcoin"),
                    _ => p.name.to_owned(),
                };
                f.name = te(&name);
                f.url = te("");
                if p.protocol == "electrum" {
                    f.e_host = te("");
                    f.e_port = te("50002");
                    f.e_ssl = true;
                }
            }
            f.owner = Some(model::inferred_owner(p.url));
            f.auth = match p.protocol {
                "lnd" | "btcpay" => "apikey",
                "bitcoinrpc" => "basic",
                _ => "none",
            }
            .into();
            if f.source == "preset" && p.protocol == "electrum" {
                let (h, port, ssl) = parse_electrum(p.url);
                f.e_host = te(&h);
                f.e_port = te(&port);
                f.e_ssl = ssl;
            }
        }
        None => {
            f.url = te("");
            f.name = te("");
            f.auth = "none".into();
            f.owner = Some(Owner::ThirdParty);
        }
    }
    let available = core_rpc::available_name(app, &app.settings.backend.name.text);
    let f = &mut app.settings.backend;
    f.name = te(&available);
    f.auth_val = te("");
    f.auth_val2 = te("");
    f.ln_cli = te("");
    f.ln_dir = te("");
    f.rpc_file = te("");
    f.trust_ssl = false;
    f.certificate = te("");
    f.sp = false;
    f.sp_file = te("");
    f.sp_path = te("");
    reset_test(f);
    f.rpc = Default::default();
    if preset(f).is_some_and(|p| p.protocol == "bitcoinrpc") {
        let (_, domain) = chain_domain(app, tp);
        let network = network_for(app, tp, domain.as_ref());
        rpc::defaults(&mut app.settings.backend, &network);
        rpc::find(app);
    }
}

/// What the form currently describes.
struct Derived {
    tp: &'static Type,
    preset: Option<&'static Preset>,
    editing: bool,
    is_cln: bool,
    is_electrum: bool,
    is_lnd: bool,
    is_btcpay: bool,
    show_auth: bool,
    effective_url: String,
    kind: String,
    explorer_api: bool,
    is_rpc: bool,
    http_tls: bool,
    proxy_capable: bool,
    proxy_value: Option<String>,
    /// The proxy is switched on but its host or port is blank: nothing may connect (it would
    /// otherwise connect directly).
    proxy_incomplete: bool,
    onion: bool,
    chain: String,
    network: String,
    blocked: bool,
}

fn derive(app: &App) -> Derived {
    let f = &app.settings.backend;
    let tp = ty(f.type_id);
    let preset = preset(f);
    let editing = f.initial.is_some();
    let init_kind = f.initial.as_ref().and_then(|b| b.kind.clone());
    let is_cln =
        preset.is_some_and(|p| p.protocol == "coreln") || init_kind.as_deref() == Some("coreln");
    let is_electrum = preset.is_some_and(|p| p.protocol == "electrum");
    let is_lnd = preset.is_some_and(|p| p.protocol == "lnd") || init_kind.as_deref() == Some("lnd");
    let is_btcpay =
        preset.is_some_and(|p| p.protocol == "btcpay") || init_kind.as_deref() == Some("btcpay");
    // A stored Core backend on a non-preset URL edits as `custom`: its kind, not the preset,
    // decides that it has credentials, or saving any field would clear them.
    let is_core = preset.is_some_and(|p| p.protocol == "bitcoinrpc")
        || init_kind.as_deref() == Some("bitcoinrpc");
    let show_auth = is_core || is_lnd || is_btcpay;
    let effective_url = if is_electrum {
        electrum_url(&f.e_host.text, &f.e_port.text, f.e_ssl)
    } else if is_cln {
        let u = f.url.text.trim();
        if u.is_empty() || u.to_lowercase().starts_with("cln://commando") {
            "cln://local".into()
        } else {
            u.to_owned()
        }
    } else {
        if is_core {
            core_rpc::endpoint(&f.url.text)
        } else {
            f.url.text.trim().to_owned()
        }
    };
    let kind = preset
        .map(|p| p.protocol.to_owned())
        .or(init_kind)
        .unwrap_or_else(|| match tp.net_kind {
            Net::Liquid => "electrum".into(),
            Net::Ln => "lnd".into(),
            _ => "esplora".into(),
        });
    let explorer_api = kind == "esplora" || kind == "liquid-esplora";
    let is_rpc = kind == "bitcoinrpc";
    let public_endpoint = public_presets(tp)
        .iter()
        .any(|p| p.url.trim().eq_ignore_ascii_case(effective_url.trim()));
    let http_tls = f.source == "custom"
        && !public_endpoint
        && effective_url.to_lowercase().starts_with("https://")
        && (explorer_api || is_rpc);
    let proxy_capable = tp.net_kind != Net::Ln
        && [
            "bitcoinrpc",
            "btcpay",
            "electrum",
            "esplora",
            "liquid-esplora",
            "mempool",
        ]
        .contains(&kind.as_str());
    let proxy_value = (proxy_capable
        && f.use_proxy
        && !f.proxy_host.text.trim().is_empty()
        && !f.proxy_port.text.trim().is_empty())
    .then(|| format!("{}:{}", f.proxy_host.text.trim(), f.proxy_port.text.trim()));
    let proxy_incomplete = proxy_capable && f.use_proxy && proxy_value.is_none();
    let onion = proxy_capable && model::is_onion(&effective_url);
    let (chain, domain) = chain_domain(app, tp);
    let network = network_for(app, tp, domain.as_ref());
    let scope = app.read("ui.networks.binding");
    let scope_loading = app.settings.is_busy("settings.backend_scope") && scope.is_none();
    let bound = scope.is_some_and(|s| s["state"].as_str() == Some("bound"));
    let blocked = !editing
        && (scope_loading
            || scope.is_none()
            || (bound
                && (domain.is_none()
                    || (f.source == "preset" && !preset.is_some_and(|p| p.network == network)))));
    Derived {
        tp,
        preset,
        editing,
        is_cln,
        is_electrum,
        is_lnd,
        is_btcpay,
        show_auth,
        effective_url,
        kind,
        explorer_api,
        is_rpc,
        http_tls,
        proxy_capable,
        proxy_value,
        proxy_incomplete,
        onion,
        chain,
        network,
        blocked,
    }
}

/// The onion effect: an onion endpoint turns the proxy on (Tor's default port) and plain TCP
/// / `http://` for the connection. Run every frame while the dialog is open.
pub fn fixup(app: &mut App) -> bool {
    if !app.settings.backend.open {
        return false;
    }
    if drop_stale_pin(app) {
        return true;
    }
    let d = derive(app);
    if d.is_rpc && rpc::fixup(&mut app.settings.backend, &d) {
        rpc::find(app);
        return true;
    }
    // The book's network arrives after the dialog opens: a new backend on a public server
    // moves to the first one serving that network.
    if !d.editing
        && app.settings.backend.source == "preset"
        && d.tp.net_kind != Net::Ln
        && d.preset.is_some_and(|p| p.network != d.network)
        && let Some(p) = presets_on(d.tp, &d.network).first()
    {
        app.settings.backend.preset = p.id.into();
        apply_preset(app);
        return true;
    }
    if !d.onion {
        return false;
    }
    let f = &mut app.settings.backend;
    let mut changed = false;
    if !f.use_proxy {
        f.use_proxy = true;
        changed = true;
    }
    if f.proxy_host.text.trim().is_empty() {
        f.proxy_host = te("127.0.0.1");
        changed = true;
    }
    if f.proxy_port.text.trim().is_empty() {
        f.proxy_port = te("9050");
        changed = true;
    }
    if d.is_electrum
        && crate::onboarding::model::default_onion_tcp(&f.e_host.text, &f.e_port.text, f.e_ssl)
    {
        f.e_ssl = false;
        f.e_port = te("50001");
        changed = true;
    }
    if !d.is_electrum {
        let u = f.url.text.trim();
        if !u.is_empty() && !u.contains("://") && model::is_onion(u) {
            let mut e = te(&format!("http://{u}"));
            e.focused = f.url.focused;
            f.url = e;
            changed = true;
        }
    }
    if changed {
        reset_test(f);
    }
    changed
}

fn preserved_proxy(f: &BackendForm) -> Option<&str> {
    let p = f.initial.as_ref()?.proxy.as_ref()?.as_ref()?;
    if !f.use_proxy || f.proxy_host.text.trim() != p.host || f.proxy_port.text.trim() != p.port {
        return None;
    }
    p.redacted_route.as_deref()
}

fn keep_login(f: &BackendForm) -> bool {
    f.initial.as_ref().is_some_and(|b| {
        b.auth == f.auth
            && (b.auth != "cookiefile"
                || core_rpc::direct(&b.url, matches!(b.proxy, Some(Some(_)))))
            && model::http_origin(&b.url)
                .is_some_and(|origin| Some(origin) == model::http_origin(f.url.text.trim()))
    })
}

fn login_complete(f: &BackendForm, d: &Derived) -> bool {
    if !d.is_rpc {
        return true;
    }
    let value = f.auth_val.text.trim();
    match f.auth.as_str() {
        "detected" => rpc::active(f, d),
        "cookiefile" => {
            core_rpc::direct(&d.effective_url, f.use_proxy)
                && if value.is_empty() {
                    keep_login(f)
                } else {
                    core_rpc::valid_cookie_path(&core_rpc::cookie_path(value, &d.network))
                }
        }
        "basic" => keep_login(f) || (!value.is_empty() && !f.auth_val2.text.trim().is_empty()),
        _ => false,
    }
}

/// Editing a label, owner or concurrency limit needs no connection. Keep the
/// stored transport intact, including any parts hidden from the desktop.
fn core_metadata_only(f: &BackendForm, d: &Derived) -> bool {
    let Some(b) = &f.initial else { return false };
    let proxy = b.proxy.as_ref().and_then(Option::as_ref);
    d.is_rpc
        && b.kind.as_deref() == Some("bitcoinrpc")
        && !f.credentials_only
        && keep_login(f)
        && d.effective_url == b.url
        && d.network == b.network.as_deref().unwrap_or("main")
        && f.use_proxy == proxy.is_some()
        && proxy.is_none_or(|p| {
            f.proxy_host.text.trim() == p.host && f.proxy_port.text.trim() == p.port
        })
        && f.trust_ssl == b.trust_ssl.unwrap_or(false)
        && f.certificate.text.trim() == b.certificate.as_deref().unwrap_or("").trim()
        && f.auth_val.text.is_empty()
        && f.auth_val2.text.is_empty()
}

fn can_add(app: &App, d: &Derived) -> bool {
    let f = &app.settings.backend;
    let cln_ok = !d.is_cln || {
        // `coreLightningBackendModeValid`: local RPC through lightning-cli, a lightning dir or
        // an rpc file (an existing one's stored dir / file counts).
        let had_dir = f
            .initial
            .as_ref()
            .is_some_and(|b| b.lightning_dir.as_deref() == Some(model::CLN_SENTINEL_LIGHTNING_DIR));
        let had_rpc = f
            .initial
            .as_ref()
            .is_some_and(|b| b.rpc_file.as_deref() == Some(model::CLN_SENTINEL_RPC_FILE));
        !f.ln_cli.text.trim().is_empty()
            || !f.ln_dir.text.trim().is_empty()
            || !f.rpc_file.text.trim().is_empty()
            || had_dir
            || had_rpc
    };
    !d.blocked
        && (d.is_cln || f.test == "ok" || core_metadata_only(f, d) || !crate::shell::offline(app))
        && !d.proxy_incomplete
        && !f.name.text.trim().is_empty()
        && !d.effective_url.is_empty()
        && cln_ok
        && login_complete(f, d)
}

/// `testConnection` (egress: only from Test connection or Save).
fn test_connection(app: &mut App) {
    drop_stale_pin(app);
    let d = derive(app);
    if d.blocked
        || (!d.is_cln && crate::shell::offline(app))
        || d.proxy_incomplete
        || d.effective_url.is_empty()
        || !login_complete(&app.settings.backend, &d)
    {
        app.settings.backend.saving = false;
        app.settings.backend.save_after_test = false;
        return;
    }
    let f = &mut app.settings.backend;
    if d.is_cln {
        f.test = "ok";
        f.test_log = t("settings:backendModal.clnTestLog");
        if f.save_after_test {
            save_now(app);
        }
        return;
    }
    f.rpc.pending = None;
    f.test = "testing";
    f.test_details = false;
    f.save_error = None;
    let (kind, args, tag) = test_request(app, &d);
    let key = format!("{kind}{args}");
    let ticket = app.send_ticket(kind, args, tag);
    app.settings.backend.test_run = Some((ticket, key));
}

/// The test request for the form's current values: (kind, args, reply tag).
fn test_request(app: &App, d: &Derived) -> (&'static str, Value, &'static str) {
    let f = &app.settings.backend;
    if d.is_electrum {
        // The chain and network let the test check the server's genesis block.
        let mut args = json!({
            "url": d.effective_url,
            "trust_self_signed": f.e_ssl && f.trust_ssl,
            "chain": d.chain,
            "network": d.network,
        });
        if f.e_ssl && !f.trust_ssl && !f.certificate.text.trim().is_empty() {
            args["certificate"] = json!(f.certificate.text.trim());
        }
        if let Some(p) = &d.proxy_value {
            args["proxy"] = json!(p);
        }
        (
            "ui.backends.electrum.test",
            args,
            "settings.backend_test_electrum",
        )
    } else if rpc::active(f, d) {
        let mut args = json!({});
        rpc::add_reference(f, &mut args);
        (
            "ui.backends.bitcoinrpc.test",
            args,
            "settings.backend_test_rpc",
        )
    } else if d.is_rpc {
        let mut config = json!({"insecure": d.http_tls && f.trust_ssl});
        if d.http_tls && !f.trust_ssl {
            config["certificate"] = json!(f.certificate.text.trim());
        }
        if f.auth == "basic" && !f.auth_val.text.trim().is_empty() {
            config["username"] = json!(f.auth_val.text.trim());
        }
        if f.auth == "basic" && !f.auth_val2.text.trim().is_empty() {
            config["password"] = json!(f.auth_val2.text.trim());
        }
        let new_cookie = f.auth == "cookiefile" && !f.auth_val.text.trim().is_empty();
        if new_cookie {
            config["cookiefile"] = json!(core_rpc::cookie_path(&f.auth_val.text, &d.network));
        }
        let mut args = json!({"url": d.effective_url, "network": d.network, "config": config});
        // An inline probe must not inherit a saved cookie (which takes precedence
        // over basic auth) or route a new local cookie through an old proxy.
        if let Some(b) = &f.initial
            && !new_cookie
            && (keep_login(f) || (b.auth == "none" && b.url == d.effective_url))
        {
            args["backend"] = json!(b.id);
        }
        // Keep the saved proxy login on the daemon. A host:port override
        // would strip authentication from the very connection being tested.
        if let Some(p) = &d.proxy_value
            && (args.get("backend").is_none() || preserved_proxy(f).is_none())
        {
            args["proxy"] = json!(p);
        }
        (
            "ui.backends.bitcoinrpc.test",
            args,
            "settings.backend_test_rpc",
        )
    } else {
        let mut args = json!({"url": d.effective_url, "insecure": d.http_tls && f.trust_ssl});
        if d.http_tls && !f.trust_ssl && !f.certificate.text.trim().is_empty() {
            args["certificate"] = json!(f.certificate.text.trim());
        }
        if let Some(p) = &d.proxy_value {
            args["proxy"] = json!(p);
        }
        ("ui.backends.http.test", args, "settings.backend_test_http")
    }
}

/// Whether a test reply belongs to the form's current values (else the form was edited, or
/// another form opened, since it was sent: its result says nothing about these values).
fn test_is_current(app: &mut App) -> bool {
    let Some((_, asked)) = app.settings.backend.test_run.take() else {
        return false;
    };
    let d = derive(app);
    let (kind, args, _) = test_request(app, &d);
    asked == format!("{kind}{args}")
}

/// `save`: tests first unless the last test of these values passed.
fn save(app: &mut App) {
    drop_stale_pin(app);
    let d = derive(app);
    if app.settings.backend.saving || !can_add(app, &d) {
        return;
    }
    app.settings.select = None;
    let f = &mut app.settings.backend;
    f.saving = true;
    if f.test == "ok" || d.is_cln || core_metadata_only(f, &d) {
        save_now(app);
    } else {
        f.save_after_test = true;
        test_connection(app);
    }
}

fn save_now(app: &mut App) {
    let d = derive(app);
    let f = &mut app.settings.backend;
    f.save_after_test = false;
    let secret = f.auth_val.text.trim().to_owned();
    let pw = f.auth_val2.text.trim().to_owned();
    let initial = f.initial.clone();
    let preserve_redacted = preserved_proxy(f).map(Box::from);
    let tls_fields = (d.is_electrum && f.e_ssl) || d.http_tls || d.is_lnd;
    let cert_used =
        ((d.is_electrum && f.e_ssl && !f.trust_ssl) || (d.http_tls && !f.trust_ssl) || d.is_lnd)
            && !f.certificate.text.trim().is_empty();
    let btc = d.tp.net_kind == Net::Btc;
    let auth = if d.show_auth {
        f.auth.clone()
    } else {
        "none".into()
    };
    let backend = Backend {
        id: initial
            .as_ref()
            .map(|b| b.id.clone())
            .unwrap_or_else(|| f.name.text.trim().to_owned()),
        name: initial
            .as_ref()
            .filter(|b| b.edit_name() == f.name.text.trim())
            .map_or_else(|| f.name.text.trim().to_owned(), |b| b.name.clone()),
        url: d.effective_url.clone(),
        net_kind: d.tp.net_kind,
        kind: Some(d.kind.clone()),
        chain: Some(d.chain.clone()),
        network: Some(d.network.clone()),
        health: t(if initial.is_some() {
            "settings:backendModal.healthJustChecked"
        } else {
            "settings:backendModal.healthJustAdded"
        }),
        on: true,
        auth: auth.clone(),
        auth_header: (d.show_auth && auth == "bearer" && !secret.is_empty())
            .then(|| format!("Bearer {secret}")),
        token: (d.show_auth && auth == "apikey" && !secret.is_empty()).then(|| secret.clone()),
        username: (d.show_auth && auth == "basic" && !secret.is_empty()).then(|| secret.clone()),
        password: (d.show_auth && auth == "basic" && !pw.is_empty()).then(|| pw.clone()),
        cookiefile: (d.is_rpc && auth == "cookiefile" && !secret.is_empty())
            .then(|| core_rpc::cookie_path(&secret, &d.network)),
        lightning_cli: (d.is_cln && !f.ln_cli.text.trim().is_empty())
            .then(|| f.ln_cli.text.trim().to_owned()),
        lightning_dir: (d.is_cln && !f.ln_dir.text.trim().is_empty())
            .then(|| f.ln_dir.text.trim().to_owned()),
        rpc_file: (d.is_cln && !f.rpc_file.text.trim().is_empty())
            .then(|| f.rpc_file.text.trim().to_owned()),
        trust_ssl: tls_fields.then_some(f.trust_ssl),
        infrastructure_owner: if d.tp.net_kind == Net::Ln {
            None
        } else {
            f.owner
        },
        certificate: cert_used.then(|| f.certificate.text.trim().to_owned()),
        silent_payments: btc.then_some(f.sp),
        sp_scan_file: (btc && f.sp && !f.sp_file.text.trim().is_empty())
            .then(|| f.sp_file.text.trim().to_owned()),
        sp_scan_path: (btc && f.sp && !f.sp_path.text.trim().is_empty())
            .then(|| f.sp_path.text.trim().to_owned()),
        parallel_wallets: f.parallel.parse().ok(),
        proxy: if d.proxy_capable {
            Some(d.proxy_value.as_ref().map(|_| Proxy {
                host: f.proxy_host.text.trim().to_owned(),
                port: f.proxy_port.text.trim().to_owned(),
                redacted_route: preserve_redacted,
            }))
        } else {
            None
        },
        ..Backend::default()
    };
    let mut payload = model::backend_payload(&backend);
    if core_metadata_only(f, &d) {
        let metadata = |key: &str| {
            matches!(
                key,
                "display_name"
                    | "infrastructure_owner"
                    | "parallel_wallets"
                    | "silent_payments"
                    | "silent_payment_scan_file"
                    | "silent_payment_scan_path"
            )
        };
        payload
            .as_object_mut()
            .unwrap()
            .retain(|k, _| matches!(k.as_str(), "name" | "config" | "clear"));
        if let Some(fields) = payload.get_mut("config").and_then(Value::as_object_mut) {
            fields.retain(|key, _| metadata(key));
        }
        if let Some(clear) = payload.get_mut("clear").and_then(Value::as_array_mut) {
            clear.retain(|key| key.as_str().is_some_and(metadata));
        }
    }
    if rpc::active(f, &d) {
        rpc::add_reference(f, &mut payload);
    }
    let kind = match &initial {
        Some(b) => {
            payload["name"] = json!(b.id);
            "ui.backends.update"
        }
        None => "ui.backends.create",
    };
    let wallet = (initial.is_none() && backend.kind.as_deref() == Some("coreln")).then(|| {
        json!({
            "label": backend.name, "kind": "coreln", "backend": backend.name,
            "chain": backend.chain, "network": backend.network
        })
    });
    submit_save(app, kind, payload, wallet);
}

pub(super) fn submit_save(
    app: &mut App,
    kind: &str,
    payload: Value,
    pending_wallet: Option<Value>,
) -> String {
    let preserved = if kind == "ui.backends.update" {
        preserved_proxy(&app.settings.backend)
    } else {
        None
    };
    let core = crate::core_status::selection_with_proxy(app, &payload, preserved);
    let (id, ticket) = app.send_ticket_id(kind, payload, "settings.backend_save");
    app.settings.backend.save_ticket = Some(ticket.clone());
    app.settings.backend_saves.push(SaveRun {
        core,
        ticket,
        pending_wallet,
    });
    id
}

fn saved_backend(app: &mut App, r: &Reply) {
    let Some(index) = app
        .settings
        .backend_saves
        .iter()
        .position(|run| run.ticket.answers(app))
    else {
        return;
    };
    let run = app.settings.backend_saves.swap_remove(index);
    if r.error.is_none() {
        crate::core_status::connected(app, run.core);
    }
    // Resuming navigation can start journal processing or a read of the wallet
    // list. Queue the paired Core Lightning wallet on the daemon first.
    if r.error.is_none()
        && let Some(wallet) = run.pending_wallet
    {
        send(app, "ui.wallets.create", wallet, "settings.backend_wallet");
    }
    let f = &mut app.settings.backend;
    let owns_editor = f.open && f.save_ticket.as_ref() == Some(&run.ticket);
    if owns_editor {
        f.save_ticket = None;
        f.saving = false;
        if r.error.is_some() {
            f.test = "fail";
            f.test_log.clear();
            f.core_health = None;
            f.core_certificate = None;
            f.save_error = Some(
                if r.error_detail["code"] == "conflict" && f.initial.is_none() {
                    f.name.focused = true;
                    "connections:add.core.nameTaken"
                } else {
                    "connections:add.core.saveFailed"
                },
            );
        } else {
            let resume_wallet = f.return_to_liquid_wallet
                && app.settings.pending_navigation.is_none()
                && app.settings.discard.is_none()
                && super::showing(app)
                && !app.ov.add_open;
            super::subpage::saved(app);
            if resume_wallet {
                super::close(app);
                crate::wallets::add::open(app, Some("liquid-descriptor"));
            }
        }
    }
    if !owns_editor || (r.error.is_some() && app.settings.pending_navigation.is_some()) {
        let (tone, key) = if r.error.is_some() {
            (ToastTone::Error, "settings:backendModal.saveError")
        } else {
            (ToastTone::Success, "settings:backendModal.saved")
        };
        let reason = r.error.as_ref().map(|_| {
            t(if owns_editor {
                app.settings
                    .backend
                    .save_error
                    .unwrap_or("connections:add.core.saveFailed")
            } else {
                "connections:add.core.saveFailed"
            })
        });
        app.toast(tone, &t(key), reason, None);
    }
    if r.error.is_none() {
        super::refresh_backends(app);
    }
}

fn delete(app: &mut App) {
    let Some(b) = app.settings.backend.initial.clone() else {
        return;
    };
    if !b.wallet_refs.is_empty() {
        // Wallet labels are user data.
        app.toast(
            ToastTone::Error,
            &t("settings:deleteBackend.blockedTitle"),
            Some(tr(
                "settings:deleteBackend.walletWarning",
                &[("wallets", &b.wallet_refs.join("\n- "))],
            )),
            Some("backend-delete"),
        );
        return;
    }
    super::dialogs::confirm(
        app,
        super::controls::Ask::tr("settings:deleteBackend.confirm", &[("name", &b.label())]),
        super::dialogs::Confirmed::DeleteBackend(b.id.clone()),
    );
}

pub fn on_reply(app: &mut App, tag: &str, r: &Reply) {
    if tag == rpc::TAG {
        rpc::reply(app, r);
        return;
    }
    if matches!(
        tag,
        "settings.backend_test_electrum"
            | "settings.backend_test_http"
            | "settings.backend_test_rpc"
    ) && !test_is_current(app)
    {
        // A test of other values: no result for these, and nothing is saved from it.
        let f = &mut app.settings.backend;
        if f.test == "testing" {
            f.test = "idle";
        }
        if f.save_after_test {
            f.save_after_test = false;
            f.saving = false;
        }
        return;
    }
    let rpc_error = if tag == "settings.backend_test_rpc" {
        core_rpc::test_error(r, &derive(app).network)
    } else {
        None
    };
    let f = &mut app.settings.backend;
    match tag {
        "settings.backend_test_electrum" | "settings.backend_test_http" => {
            let ok = r.error.is_none() && r.data["ok"].as_bool() == Some(true);
            f.test = if ok { "ok" } else { "fail" };
            f.test_log = match &r.error {
                Some(e) => e.clone(),
                None => r.data["logs"]
                    .as_array()
                    .into_iter()
                    .flatten()
                    .filter_map(Value::as_str)
                    .collect::<Vec<_>>()
                    .join("\n"),
            };
            after_test(app, ok, false);
        }
        "settings.backend_test_rpc" => {
            let ok = rpc_error.is_none();
            f.test = if ok { "ok" } else { "fail" };
            f.test_log = rpc_error.map(t).unwrap_or_default();
            f.core_certificate = core_rpc::certificate_failure(r);
            f.core_health = ok.then(|| r.data.clone());
            after_test(app, ok, true);
        }
        "settings.backend_save" => saved_backend(app, r),
        "settings.cert_fetch" | "settings.cert_trust" => {
            certtrust::on_reply(app, &CERT_HOST, tag, r);
        }
        "settings.backend_delete" => {
            let deleting = app.settings.backend.deleting.take();
            match &r.error {
                Some(e) => app.toast(
                    ToastTone::Error,
                    &t("settings:deleteBackend.failedTitle"),
                    Some(e.clone()),
                    Some("backend-delete"),
                ),
                None => {
                    if let Some(id) = deleting {
                        crate::core_status::forget(app, &id);
                    }
                    app.settings.backend.open = false;
                    super::refresh_backends(app);
                }
            }
        }
        _ => {}
    }
}

fn test_failure_reason(log: &str) -> Option<String> {
    (!log.trim().is_empty()).then(|| t(core_rpc::connection_issue(log)))
}

fn after_test(app: &mut App, ok: bool, rpc: bool) {
    let f = &mut app.settings.backend;
    if f.save_after_test {
        if ok {
            save_now(app);
        } else {
            f.save_after_test = false;
            f.saving = false;
            if app.settings.pending_navigation.is_some() {
                let reason = if rpc {
                    Some(f.test_log.clone())
                } else {
                    test_failure_reason(&f.test_log)
                };
                app.toast(
                    ToastTone::Error,
                    &t("settings:backendModal.saveError"),
                    reason,
                    None,
                );
            }
        }
    }
}

/// The status card's certificate block: its label, a line, and an optional action.
fn cert_block(tk: &Tk, line: El, action: Option<El>) -> El {
    col()
        .key("set-be-cert-row")
        .w_full()
        .gap(tk.r(0.375))
        .pt(tk.r(0.5))
        .border_sides([1.0, 0.0, 0.0, 0.0], tk.border)
        .border_layout()
        .child(
            text(t("settings:certificateTrust.rowLabel"))
                .font(tk.tsm(500.0))
                .color(tk.fg),
        )
        .child(line)
        .children(action.map(|a| row().w_full().pt(tk.r(0.25)).child(a)))
}

/// A form field that resets the last test when edited.
#[allow(clippy::too_many_arguments)]
fn field(
    tk: &Tk,
    edit: &TextEdit,
    key: &str,
    label: &str,
    placeholder: &str,
    secure: bool,
    enabled: bool,
    mono: bool,
    on_edit: fn(&mut App) -> &mut TextEdit,
) -> El {
    labelled(
        tk,
        label,
        input_with_change(
            tk,
            edit,
            key,
            label,
            placeholder,
            secure,
            enabled,
            tk.r(2.25),
            mono,
            on_edit,
            match key {
                "set-be-url" => Some(rpc::endpoint_changed),
                "set-be-cookie" | "set-be-user" | "set-be-pass" => {
                    Some(|a| rpc::changed(&mut a.settings.backend))
                }
                _ => None,
            },
        ),
    )
}

fn posture_color(tk: &Tk, p: Posture) -> Color {
    match p {
        Posture::OnDevice | Posture::SelfHosted => emerald(tk),
        Posture::Shielded => tk.fg,
        Posture::Remote => super::controls::amber(tk),
    }
}

/// `NetworkMark`: the network's logo in a `size-9` slot with no frame (the owner removed the
/// web's bordered tile); Core-LN and LND keep the brand's dark tile behind their light artwork.
/// Every logo's artwork is the bitcoin coin's `size-6`. The form has no `Cx`, so logos
/// rasterise at 2× (mips keep 1× crisp).
fn mark(app: &App, tk: &Tk, tp: &Type) -> El {
    use crate::logos::{self, Logo};
    let hx = |s: &str| rune::color::hex(s).unwrap_or(Color::WHITE);
    let (logo, fill) = match tp.id {
        "coreln" => (Logo::svg(logos::CORE_LIGHTNING), Some(hx("#494120"))),
        "lnd" => (Logo::raster(logos::LIGHTNING_LABS_PNG), Some(hx("#0a0a0a"))),
        "liquid" => (Logo::svg(logos::LIQUID), None),
        _ => (Logo::svg(logos::BITCOIN), None),
    };
    let side = tk.r(2.25);
    row()
        .size(side, side)
        .center()
        .radius(tk.r(0.375))
        .fill(fill.unwrap_or(Color::TRANSPARENT))
        .a11y_hidden()
        .child(logos::fitted_at(
            app,
            2.0,
            logo,
            tk.r(logos::role::NETWORK_MARK),
            side - 2.0,
        ))
}

/// The title / description key prefix for the form's mode and scope.
pub fn copy_key(app: &App) -> &'static str {
    let f = &app.settings.backend;
    let editing = f.initial.is_some();
    let types = if editing {
        TYPES.iter().collect()
    } else {
        scoped(f.initial_type)
    };
    if editing {
        "settings:backendModal.edit"
    } else if types.len() == 1 && f.type_id == "bitcoin" {
        "settings:backendModal.addBitcoin"
    } else if types.len() == 1 && f.type_id == "liquid" {
        "settings:backendModal.addLiquid"
    } else if types.iter().all(|x| x.net_kind == Net::Ln) {
        "settings:backendModal.addLightning"
    } else {
        "settings:backendModal.addGeneric"
    }
}

fn authentication(app: &App, tk: &Tk, overlays: &mut Vec<El>, d: &Derived, mut body: El) -> El {
    let f = &app.settings.backend;
    // Authentication (secrets masked; never logged).
    let auth_label = t(if d.is_rpc {
        "connections:add.core.authMode"
    } else {
        "settings:backendModal.rpcAuthLabel"
    });
    let modes = if d.is_rpc {
        let mut options = vec![
            opt("cookiefile", t("connections:add.core.authCookiefile")),
            opt("basic", t("connections:add.core.authBasic")),
        ];
        if f.rpc.selected.is_some() {
            options.push(opt("detected", t("settings:backendModal.detectedLogin")));
        }
        options
    } else {
        ["none", "apikey", "basic", "bearer"]
            .iter()
            .map(|m| opt(*m, t(&format!("settings:backendModal.authMode.{m}"))))
            .collect()
    };
    let auth_sel = select(
        app,
        tk,
        overlays,
        "set-be-auth",
        &auth_label,
        &f.auth,
        modes,
        !f.saving && f.test != "testing",
        None,
        |a, v| {
            if a.settings.backend.auth == v {
                return;
            }
            let network = derive(a).network;
            let f = &mut a.settings.backend;
            choose_auth(f, v);
            if v == "cookiefile" && !keep_login(f) {
                f.auth_val = te(&core_rpc::default_cookie(&network));
            }
        },
    );
    let mut g = group().row(srow(app, tk, auth_label, None, vec![auth_sel]));
    let keep = d.editing && f.initial.as_ref().is_some_and(|b| b.auth == "apikey");
    match f.auth.as_str() {
        "detected" if d.is_rpc => {
            g = g.row(
                col()
                    .w_full()
                    .py(tk.r(0.875))
                    .child(muted(tk, t("onboarding:node.detected"))),
            );
        }
        "cookiefile" if d.is_rpc => {
            let hint = if !core_rpc::direct(&d.effective_url, f.use_proxy) {
                "settings:backendModal.cookieLocal"
            } else if keep_login(f) && f.auth_val.text.trim().is_empty() {
                "settings:backendModal.cookieKeep"
            } else if !core_rpc::valid_cookie_path(&core_rpc::cookie_path(
                &f.auth_val.text,
                &d.network,
            )) {
                "onboarding:connections.cookieRequired"
            } else {
                "connections:add.core.cookieHint"
            };
            let example = if keep_login(f) {
                t("settings:backendModal.cookieStored")
            } else {
                core_rpc::default_cookie(&d.network)
            };
            g = g.row(
                col()
                    .w_full()
                    .py(tk.r(0.875))
                    .gap(tk.r(0.5))
                    .child(
                        row()
                            .w_full()
                            .items_end()
                            .gap(tk.r(0.5))
                            .child(
                                field(
                                    tk,
                                    &f.auth_val,
                                    "set-be-cookie",
                                    &t("connections:add.core.cookiefile"),
                                    &example,
                                    false,
                                    !f.saving,
                                    false,
                                    |a| &mut a.settings.backend.auth_val,
                                )
                                .grow(1.0)
                                .min_w(0.0),
                            )
                            .child(rpc::path_button(tk, app, overlays)),
                    )
                    .child(muted(tk, t(hint))),
            );
        }
        "apikey" => {
            let label = t(if d.is_lnd {
                "settings:backendModal.macaroonLabel"
            } else if d.is_btcpay {
                "settings:backendModal.btcpayKeyLabel"
            } else {
                "settings:backendModal.apiKeyLabel"
            });
            let ph = if keep {
                t("settings:backendModal.apiKeyKeepPlaceholder")
            } else if d.is_lnd {
                "0201036c6e64...".into()
            } else if d.is_btcpay {
                t("settings:backendModal.btcpayKeyPlaceholder")
            } else {
                "sk_live_...".into()
            };
            let mut c = col().w_full().py(tk.r(0.875)).gap(tk.r(0.375)).child(field(
                tk,
                &f.auth_val,
                "set-be-apikey",
                &label,
                &ph,
                true,
                true,
                false,
                |a| &mut a.settings.backend.auth_val,
            ));
            if keep {
                c = c.child(muted(tk, t("settings:backendModal.apiKeyKeepHint")));
            }
            g = g.row(c);
        }
        "bearer" => {
            g = g.row(col().w_full().py(tk.r(0.875)).child(field(
                tk,
                &f.auth_val,
                "set-be-bearer",
                &t("settings:backendModal.bearerLabel"),
                "eyJ...",
                true,
                true,
                false,
                |a| &mut a.settings.backend.auth_val,
            )));
        }
        "basic" => {
            g = g.row(
                row()
                    .w_full()
                    .py(tk.r(0.875))
                    .gap(tk.r(0.75))
                    .child(
                        field(
                            tk,
                            &f.auth_val,
                            "set-be-user",
                            &t("settings:backendModal.usernameLabel"),
                            "",
                            false,
                            true,
                            false,
                            |a| &mut a.settings.backend.auth_val,
                        )
                        .grow(1.0),
                    )
                    .child(
                        field(
                            tk,
                            &f.auth_val2,
                            "set-be-pass",
                            &t("settings:backendModal.passwordLabel"),
                            "",
                            true,
                            true,
                            false,
                            |a| &mut a.settings.backend.auth_val2,
                        )
                        .grow(1.0),
                    ),
            );
        }
        _ => {}
    }
    body = body.child(g.build(app, tk));
    if d.is_rpc && f.auth == "basic" && keep_login(f) {
        body = body.child(muted(tk, t("settings:backendModal.basicStored")));
    }
    if d.is_rpc
        && f.auth == "basic"
        && core_rpc::direct(&d.effective_url, f.use_proxy)
        && !f.saving
        && f.test != "testing"
        && (core_rpc::cookie_user(&f.auth_val.text) || (keep_login(f) && f.test == "fail"))
    {
        body = body.child(core_rpc::cookie_advice(tk, |a| {
            let network = derive(a).network;
            let f = &mut a.settings.backend;
            choose_auth(f, "cookiefile");
            f.auth_val = te(&core_rpc::default_cookie(&network));
        }));
    }
    if f.credentials_only {
        let enabled = !f.saving && f.test != "testing";
        body = body.child(
            row().child(
                button(
                    tk,
                    "set-be-full",
                    Variant::Outline,
                    Size::Sm,
                    None,
                    &t("onboarding:node.rpcOptions"),
                    enabled,
                )
                .press_if(enabled, |a| a.settings.backend.credentials_only = false),
            ),
        );
    }
    body
}

/// The add / edit backend form as a Settings sub-page (was a dialog over the modal).
pub fn page(app: &App, tk: &Tk, overlays: &mut Vec<El>) -> super::subpage::Parts {
    let f = &app.settings.backend;
    let d = derive(app);
    let types = if d.editing {
        TYPES.iter().collect()
    } else {
        scoped(f.initial_type)
    };
    let copy_key = copy_key(app);
    let mut body = col().w_full().gap(tk.r(1.25));

    // Connection type cards.
    if !d.editing && types.len() > 1 {
        let mut grid = row().w_full().gap(tk.r(0.5)).flex_wrap();
        for tp in &types {
            let active = tp.id == f.type_id;
            let id = tp.id;
            let border = if active {
                if tk.dark {
                    Color::WHITE.alpha(0.45)
                } else {
                    tk.fg.alpha(0.5)
                }
            } else if tk.dark {
                Color::WHITE.alpha(0.2)
            } else {
                tk.border
            };
            let fill = if active {
                if tk.dark {
                    Color::WHITE.alpha(0.10)
                } else {
                    tk.muted
                }
            } else if tk.dark {
                Color::WHITE.alpha(0.04)
            } else {
                tk.background
            };
            grid = grid.child(
                row()
                    .key(format!("set-be-type-{id}"))
                    .w(tk.r(19.0))
                    .min_h(72.0)
                    .padding(tk.r(0.75))
                    .gap(tk.r(0.75))
                    .center_y()
                    .radius(tk.r(0.375))
                    .border(1.0, border)
                    .fill(fill)
                    .hover(if tk.dark {
                        Color::WHITE.alpha(0.08)
                    } else {
                        tk.muted
                    })
                    .role("radio")
                    .checked(active)
                    .label(tp.label)
                    .focusable(true)
                    .on_press(move |a: &mut App| pick_type(a, id))
                    .child(mark(app, tk, tp))
                    .child(
                        col()
                            .min_w(0.0)
                            .gap(tk.r(0.125))
                            .child(text(tp.label).font(tk.tsm(500.0)).color(tk.fg))
                            .child(
                                text(t(tp.subtitle_key))
                                    .font(tk.txs(400.0))
                                    .color(tk.muted_fg)
                                    .wrap(),
                            ),
                    ),
            );
        }
        body = body.child(
            col()
                .w_full()
                .gap(tk.r(0.75))
                .child(
                    col()
                        .gap(tk.r(0.25))
                        .child(
                            text(t(&format!("{copy_key}.selectorLabel")))
                                .font(tk.tsm(500.0))
                                .color(tk.fg),
                        )
                        .child(muted(tk, t(d.tp.desc_key))),
                )
                .child(grid),
        );
    }

    // Source / preset / endpoint type.
    let show_source = !d.editing && d.tp.net_kind != Net::Ln;
    let pubs = presets_on(d.tp, &d.network);
    let types = endpoint_types(d.tp);
    let show_preset = !d.editing && !pubs.is_empty() && f.source == "preset";
    let show_custom_proto = !d.editing && types.len() > 1 && f.source == "custom";
    if show_source || show_preset || show_custom_proto {
        let mut g = group();
        if show_source {
            let mut dsc = col().w_full();
            if d.blocked && app.read("ui.networks.binding").is_some() {
                dsc = dsc.child(
                    text(tr(
                        "settings:bookNetwork.customBackend",
                        &[("network", &d.network)],
                    ))
                    .font(tk.tsm(400.0))
                    .color(tk.muted_fg)
                    .wrap()
                    .role("status"),
                );
            }
            dsc = dsc.child(muted(tk, t("settings:backendModal.backendSourceHint")));
            let sel = select(
                app,
                tk,
                overlays,
                "set-be-source",
                &t("settings:backendModal.backendSourceLabel"),
                f.source,
                vec![
                    opt("preset", t("settings:backendModal.presetTab")),
                    opt("custom", t("settings:backendModal.customTab")),
                ],
                true,
                None,
                set_source,
            );
            g = g.row(srow(
                app,
                tk,
                t("settings:backendModal.backendSourceLabel"),
                Some(dsc),
                vec![sel],
            ));
        }
        if show_preset {
            let mut dsc = col()
                .w_full()
                .child(muted(tk, t("settings:backendModal.presetEndpointHint")));
            if let Some(p) = d.preset {
                dsc = dsc.child(muted(tk, p.label));
            }
            let sel = select(
                app,
                tk,
                overlays,
                "set-be-preset",
                &t("settings:backendModal.presetEndpointLabel"),
                &f.preset,
                pubs.iter()
                    .map(|p| super::controls::Opt {
                        value: p.id.into(),
                        label: p.provider.unwrap_or(p.name).into(),
                        title: Some(p.label.into()),
                        disabled: false,
                    })
                    .collect(),
                true,
                Some(&t("settings:backendModal.presetPlaceholder")),
                |a, v| {
                    a.settings.backend.preset = v.to_owned();
                    apply_preset(a);
                },
            );
            g = g.row(srow(
                app,
                tk,
                t("settings:backendModal.presetEndpointLabel"),
                Some(dsc),
                vec![sel],
            ));
        }
        if show_custom_proto {
            let sel = select(
                app,
                tk,
                overlays,
                "set-be-proto",
                &t("settings:backendModal.endpointTypeLabel"),
                &f.preset,
                types.iter().map(|p| opt(p.id, p.label)).collect(),
                true,
                None,
                |a, v| {
                    a.settings.backend.preset = v.to_owned();
                    apply_preset(a);
                },
            );
            g = g.row(srow(
                app,
                tk,
                t("settings:backendModal.endpointTypeLabel"),
                Some(muted(tk, t("settings:backendModal.endpointTypeHint"))),
                vec![sel],
            ));
        }
        body = body.child(g.build(app, tk));
    }

    // Connection: name, then the endpoint.
    let locked = f.source == "preset" && !d.editing;
    let mut fields = col().w_full().py(tk.r(0.875)).gap(tk.r(0.75));
    if d.is_rpc
        && core_rpc::direct(&d.effective_url, f.use_proxy)
        && let Some(suggestions) = rpc::actions(tk, f)
    {
        if f.credentials_only {
            body = body.child(suggestions);
        } else {
            fields = fields.child(suggestions);
        }
    }
    fields = fields.child(field(
        tk,
        &f.name,
        "set-be-name",
        &t("settings:backendModal.displayNameLabel"),
        &t("settings:backendModal.displayNamePlaceholder"),
        false,
        true,
        false,
        |a| &mut a.settings.backend.name,
    ));
    let endpoint = if d.is_electrum {
        let host_ph = t(if d.tp.net_kind == Net::Liquid {
            "settings:backendModal.hostPlaceholderLiquid"
        } else {
            "settings:backendModal.hostPlaceholderBitcoin"
        });
        row()
            .w_full()
            .min_w(0.0)
            .gap(tk.r(0.75))
            .child(
                field(
                    tk,
                    &f.e_host,
                    "set-be-host",
                    &t("settings:backendModal.hostLabel"),
                    &host_ph,
                    false,
                    !locked,
                    false,
                    |a| &mut a.settings.backend.e_host,
                )
                .grow(1.0)
                .min_w(0.0),
            )
            .child(
                field(
                    tk,
                    &f.e_port,
                    "set-be-port",
                    &t("settings:backendModal.portLabel"),
                    if f.e_ssl { "50002" } else { "50001" },
                    false,
                    !locked,
                    false,
                    |a| &mut a.settings.backend.e_port,
                )
                .w(120.0),
            )
    } else {
        col().w_full().min_w(0.0).child(field(
            tk,
            &f.url,
            "set-be-url",
            &t(if d.is_rpc {
                "connections:add.core.url"
            } else {
                "settings:backendModal.endpointUrlLabel"
            }),
            if d.is_rpc {
                "http://127.0.0.1:8332"
            } else {
                "https://..."
            },
            false,
            !locked,
            false,
            |a| &mut a.settings.backend.url,
        ))
    };
    fields = fields.child(endpoint);
    // A new backend learns what an Explorer API adds; an edited one already chose.
    if d.tp.net_kind != Net::Ln && d.explorer_api && !d.editing {
        fields = fields.child(muted(tk, t("settings:backendModal.explorerApiNote")));
    }
    if !f.credentials_only {
        body = body.child(
            group()
                .title(t("settings:backendModal.testLabel"))
                .row(fields)
                .build(app, tk),
        );
    }

    if d.is_rpc {
        body = authentication(app, tk, overlays, &d, body);
    }

    // Options in one group: who runs the server (the privacy classification it yields sits in
    // the side rail), how many wallets one sync fetches from it, and Silent Payments (a toggle
    // that reveals its scanner fields).
    let owner = if d.tp.net_kind == Net::Ln {
        None
    } else {
        f.owner
    };
    let trust = model::trust_for(
        &d.effective_url,
        d.proxy_value.is_some(),
        Some(&d.kind),
        owner,
    );
    let mut opts = group().title(t("settings:backendModal.optionsTitle"));
    let mut has_opts = false;
    if d.tp.net_kind != Net::Ln {
        let owner_sel = select(
            app,
            tk,
            overlays,
            "set-be-owner",
            &t("settings:backendModal.infraOwnerLabel"),
            f.owner.unwrap_or(Owner::ThirdParty).wire(),
            vec![
                opt("self", t("settings:backendModal.infraOwnerMine")),
                opt(
                    "third_party",
                    t("settings:backendModal.infraOwnerThirdParty"),
                ),
            ],
            true,
            None,
            |a, v| a.settings.backend.owner = Owner::parse(v),
        );
        opts = opts.row(srow(
            app,
            tk,
            t("settings:backendModal.infraOwnerLabel"),
            Some(muted(tk, t("settings:backendModal.infraOwnerHint"))),
            vec![owner_sel],
        ));
        has_opts = true;
    }
    if model::PARALLEL_KINDS.contains(&d.kind.to_lowercase().as_str()) {
        let current = if f.parallel.is_empty() {
            PARALLEL_AUTO
        } else {
            f.parallel.as_str()
        };
        let parallel_sel = select(
            app,
            tk,
            overlays,
            "set-be-parallel",
            &t("settings:backendModal.parallelWalletsLabel"),
            current,
            std::iter::once(opt(
                PARALLEL_AUTO,
                t("settings:backendModal.parallelWalletsAuto"),
            ))
            .chain((1..=PARALLEL_MAX).map(|n| opt(n.to_string(), n.to_string())))
            .collect(),
            true,
            None,
            |a, v| a.settings.backend.parallel = v.to_owned(),
        );
        opts = opts.row(srow(
            app,
            tk,
            t("settings:backendModal.parallelWalletsLabel"),
            Some(muted(tk, t("settings:backendModal.parallelWalletsHint"))),
            vec![parallel_sel],
        ));
        has_opts = true;
    }
    if d.tp.net_kind == Net::Btc {
        opts = opts.row(srow(
            app,
            tk,
            t("settings:backendModal.silentPaymentsLabel"),
            Some(muted(tk, t("settings:backendModal.silentPaymentsHint"))),
            vec![switch(
                tk,
                "set-be-sp",
                f.sp,
                &t("settings:backendModal.silentPaymentsLabel"),
                true,
                |a, v| {
                    a.settings.backend.sp = v;
                    reset_test(&mut a.settings.backend);
                },
            )],
        ));
        has_opts = true;
        if f.sp {
            opts = opts.row(
                col()
                    .w_full()
                    .py(tk.r(0.875))
                    .gap(tk.r(0.75))
                    .child(muted(
                        tk,
                        t("settings:backendModal.silentPaymentsScannerConfigHint"),
                    ))
                    .child(field(
                        tk,
                        &f.sp_file,
                        "set-be-sp-file",
                        &t("settings:backendModal.silentPaymentsScanFileLabel"),
                        &t("settings:backendModal.silentPaymentsScanFilePlaceholder"),
                        false,
                        true,
                        false,
                        |a| &mut a.settings.backend.sp_file,
                    ))
                    .child(field(
                        tk,
                        &f.sp_path,
                        "set-be-sp-path",
                        &t("settings:backendModal.silentPaymentsScanPathLabel"),
                        &t("settings:backendModal.silentPaymentsScanPathPlaceholder"),
                        false,
                        true,
                        false,
                        |a| &mut a.settings.backend.sp_path,
                    )),
            );
        }
    }
    if has_opts && !f.credentials_only {
        body = body.child(opts.build(app, tk));
    }

    // Core Lightning local access.
    if d.is_cln {
        let mut c = col().w_full().gap(tk.r(0.75)).child(
            col()
                .gap(tk.r(0.25))
                .child(
                    text(t("settings:backendModal.corelnAccessLabel"))
                        .font(tk.tsm(500.0))
                        .color(tk.fg),
                )
                .child(muted(tk, t("settings:backendModal.corelnAccessHint"))),
        );
        if f.initial.as_ref().is_some_and(model::is_coreln_commando) {
            let amber = rune::color::hex("#f59e0b").unwrap();
            c = c.child(
                col()
                    .w_full()
                    .px(tk.r(0.75))
                    .py(tk.r(0.5))
                    .radius(tk.r(0.375))
                    .border(1.0, amber.alpha(0.5))
                    .fill(amber.alpha(0.1))
                    .role("alert")
                    .child(
                        text(t("settings:backendModal.corelnCommandoUnsupported"))
                            .font(tk.tsm(500.0))
                            .color(super::controls::amber_soft(tk))
                            .wrap(),
                    )
                    .child(
                        text(t("settings:backendModal.corelnCommandoHint"))
                            .font(tk.tsm(400.0))
                            .color(super::controls::amber_soft(tk))
                            .wrap(),
                    )
                    .child(
                        text(t("settings:backendModal.corelnCommandoConvert"))
                            .font(tk.tsm(400.0))
                            .color(super::controls::amber_soft(tk))
                            .wrap(),
                    ),
            );
        }
        c = c
            .child(
                row()
                    .w_full()
                    .gap(tk.r(0.75))
                    .child(
                        field(
                            tk,
                            &f.ln_cli,
                            "set-be-lncli",
                            &t("settings:backendModal.lightningCliLabel"),
                            "lightning-cli",
                            false,
                            true,
                            false,
                            |a| &mut a.settings.backend.ln_cli,
                        )
                        .grow(1.0),
                    )
                    .child(
                        field(
                            tk,
                            &f.ln_dir,
                            "set-be-lndir",
                            &t("settings:backendModal.lightningDirLabel"),
                            "~/.lightning",
                            false,
                            true,
                            false,
                            |a| &mut a.settings.backend.ln_dir,
                        )
                        .grow(1.0),
                    ),
            )
            .child(field(
                tk,
                &f.rpc_file,
                "set-be-rpcfile",
                &t("settings:backendModal.rpcFileLabel"),
                "lightning-rpc",
                false,
                true,
                false,
                |a| &mut a.settings.backend.rpc_file,
            ))
            .child(muted(tk, t("settings:backendModal.rpcFileHint")));
        body = body.child(c);
    }

    // Advanced: TLS and proxy.
    let show_adv = (d.is_electrum && f.source == "custom") || d.http_tls || d.proxy_capable;
    if show_adv && !f.credentials_only {
        let mut rows: Vec<El> = vec![];
        if d.is_electrum && f.source == "custom" {
            rows.push(srow(
                app,
                tk,
                t("settings:backendModal.useSslLabel"),
                Some(muted(tk, t("settings:backendModal.useSslHint"))),
                vec![switch(
                    tk,
                    "set-be-ssl",
                    f.e_ssl,
                    &t("settings:backendModal.useSslLabel"),
                    true,
                    |a, v| {
                        let f = &mut a.settings.backend;
                        f.e_ssl = v;
                        if !v {
                            f.trust_ssl = false;
                            f.certificate = te("");
                        }
                        if f.e_port.text == "50002" || f.e_port.text == "50001" {
                            f.e_port = te(if v { "50002" } else { "50001" });
                        }
                        reset_test(f);
                    },
                )],
            ));
            rows.push(srow(
                app,
                tk,
                t("settings:backendModal.trustSelfSignedLabel"),
                Some(muted(tk, t("settings:backendModal.trustSelfSignedHint"))),
                vec![switch(
                    tk,
                    "set-be-trust",
                    f.trust_ssl,
                    &t("settings:backendModal.trustSelfSignedLabel"),
                    f.e_ssl,
                    |a, v| {
                        a.settings.backend.trust_ssl = v;
                        reset_test(&mut a.settings.backend);
                    },
                )],
            ));
            let mut cert = col().w_full().py(tk.r(0.875)).gap(tk.r(0.5)).child(field(
                tk,
                &f.certificate,
                "set-be-cert",
                &t("settings:backendModal.certificateLabel"),
                &t("settings:backendModal.certificatePlaceholder"),
                false,
                f.e_ssl && !f.trust_ssl,
                false,
                |a| &mut a.settings.backend.certificate,
            ));
            if f.e_ssl && f.trust_ssl {
                cert = cert.child(muted(tk, t("settings:backendModal.certificateIgnored")));
            }
            rows.push(cert);
        }
        if d.http_tls {
            rows.push(srow(
                app,
                tk,
                t("settings:backendModal.trustSelfSignedLabel"),
                Some(muted(tk, t("settings:backendModal.trustSelfSignedHint"))),
                vec![switch(
                    tk,
                    "set-be-http-trust",
                    f.trust_ssl,
                    &t("settings:backendModal.trustSelfSignedLabel"),
                    true,
                    |a, v| {
                        a.settings.backend.trust_ssl = v;
                        reset_test(&mut a.settings.backend);
                    },
                )],
            ));
            let mut cert = col().w_full().py(tk.r(0.875)).gap(tk.r(0.5)).child(field(
                tk,
                &f.certificate,
                "set-be-http-cert",
                &t("settings:backendModal.certificateLabel"),
                &t("settings:backendModal.certificatePlaceholder"),
                false,
                !f.trust_ssl,
                false,
                |a| &mut a.settings.backend.certificate,
            ));
            if f.trust_ssl {
                cert = cert.child(muted(tk, t("settings:backendModal.certificateIgnored")));
            }
            rows.push(cert);
        }
        if d.proxy_capable {
            if d.onion {
                rows.push(
                    col()
                        .w_full()
                        .py(tk.r(0.875))
                        .child(
                            text(t("settings:backendModal.onionDetectedTitle"))
                                .font(tk.tsm(500.0))
                                .color(tk.fg),
                        )
                        .child(muted(tk, t("settings:backendModal.onionDetectedBody"))),
                );
            }
            rows.push(srow(
                app,
                tk,
                t("settings:backendModal.useProxyLabel"),
                Some(muted(tk, t("settings:backendModal.useProxyHint"))),
                vec![switch(
                    tk,
                    "set-be-proxy",
                    f.use_proxy,
                    &t("settings:backendModal.useProxyLabel"),
                    true,
                    |a, v| {
                        a.settings.backend.use_proxy = v;
                        rpc::changed(&mut a.settings.backend);
                    },
                )],
            ));
            if f.use_proxy {
                rows.push(
                    row()
                        .w_full()
                        .py(tk.r(0.875))
                        .gap(tk.r(0.75))
                        .child(
                            field(
                                tk,
                                &f.proxy_host,
                                "set-be-proxy-host",
                                &t("settings:backendModal.proxyHostLabel"),
                                "127.0.0.1",
                                false,
                                true,
                                false,
                                |a| &mut a.settings.backend.proxy_host,
                            )
                            .grow(1.0),
                        )
                        .child(
                            field(
                                tk,
                                &f.proxy_port,
                                "set-be-proxy-port",
                                &t("settings:backendModal.proxyPortLabel"),
                                "9050",
                                false,
                                true,
                                false,
                                |a| &mut a.settings.backend.proxy_port,
                            )
                            .grow(1.0),
                        ),
                );
            }
        }
        let default_open = f.trust_ssl || !f.certificate.text.is_empty() || f.use_proxy || d.onion;
        let title = col()
            .min_w(0.0)
            .child(
                text(t("settings:backendModal.advancedLabel"))
                    .font(tk.tsm(500.0))
                    .color(tk.fg),
            )
            .child(
                text(t("settings:backendModal.advancedHint"))
                    .font(tk.tsm(400.0))
                    .color(tk.muted_fg),
            );
        body = body.child(disclosure(
            app,
            tk,
            "set-be-advanced",
            title,
            default_open,
            rows,
            None,
        ));
    }

    // LND TLS.
    if d.is_lnd {
        let mut cert = col().w_full().py(tk.r(0.875)).gap(tk.r(0.5)).child(field(
            tk,
            &f.certificate,
            "set-be-lnd-cert",
            &t("settings:backendModal.tlsCertLabel"),
            &t("settings:backendModal.tlsCertPlaceholder"),
            false,
            !f.trust_ssl,
            false,
            |a| &mut a.settings.backend.certificate,
        ));
        cert = cert.min_w(0.0);
        body = body.child(
            group()
                .row(srow(
                    app,
                    tk,
                    t("settings:backendModal.trustTlsLabel"),
                    Some(muted(tk, t("settings:backendModal.trustTlsHint"))),
                    vec![switch(
                        tk,
                        "set-be-lnd-trust",
                        f.trust_ssl,
                        &t("settings:backendModal.trustTlsLabel"),
                        true,
                        |a, v| {
                            a.settings.backend.trust_ssl = v;
                            reset_test(&mut a.settings.backend);
                        },
                    )],
                ))
                .row(cert)
                .build(app, tk),
        );
    }

    if d.show_auth && !d.is_rpc {
        body = authentication(app, tk, overlays, &d, body);
    }

    // Connection test and its log.
    let testing = f.test == "testing";
    let cert = cert_row(app, &d);
    let test_desc = match f.test {
        "ok" => text(t("settings:backendModal.connected"))
            .font(tk.tsm(400.0))
            .color(emerald(tk)),
        "fail" if f.save_error.is_some() || d.is_rpc => {
            text(f.save_error.map(t).unwrap_or_else(|| f.test_log.clone()))
                .font(tk.tsm(400.))
                .color(tk.destructive)
                .wrap()
        }
        // A certificate the server presents but Kassiber does not trust reached the server.
        "fail" => text(t(match cert.failure {
            Some(certtrust::Problem::Changed) => "settings:backendModal.certificateChanged",
            Some(certtrust::Problem::Untrusted) => "settings:backendModal.certificateUntrusted",
            None if cert.expired => "settings:backendModal.certificateExpired",
            // The chain check's fixed log line (`kassiber_chain::probes`): reached, wrong chain.
            None if f.test_log.contains("Wrong network: ") => "settings:backendModal.wrongNetwork",
            None if f.test_log.contains("Chain check failed: ") => {
                "settings:backendModal.chainUnknown"
            }
            None => crate::core_rpc::connection_issue(&f.test_log),
        }))
        .font(tk.tsm(400.0))
        .color(tk.destructive)
        .wrap(),
        _ => muted(tk, t("settings:backendModal.testHint")),
    };
    let can_test = !d.blocked
        && (d.is_cln || !crate::shell::offline(app))
        && !d.proxy_incomplete
        && !d.effective_url.is_empty()
        && !testing
        && !f.saving
        && login_complete(f, &d);
    let test_btn = button(
        tk,
        "set-be-test",
        Variant::Outline,
        Size::Sm,
        None,
        &t(if testing {
            "settings:backendModal.testing"
        } else if f.test == "fail" {
            "connections:add.core.retry"
        } else {
            "settings:backendModal.testConnection"
        }),
        can_test,
    )
    .press_if(can_test, test_connection);
    // Side rail: the status card (test result, its log once there is one, the certificate),
    // the privacy classification, and Delete.
    let mut status = vec![test_desc, row().w_full().child(test_btn)];
    if d.is_rpc
        && f.test == "ok"
        && let Some(p) = &f.core_health
    {
        status[0] = crate::core_status::panel(tk, p, true);
    }
    if d.proxy_incomplete {
        // Test, Save and the certificate check wait for a complete proxy: without one they
        // would connect directly.
        status.push(
            text(t("settings:backendModal.proxyIncomplete"))
                .key("set-be-proxy-incomplete")
                .font(tk.tsm(400.0))
                .color(tk.destructive)
                .wrap()
                .w_full()
                .role("alert"),
        );
    }
    if !d.is_cln
        && let Some(note) = core_rpc::offline_notice(app, tk)
    {
        status.push(note);
    }
    if !d.is_rpc && !f.test_log.trim().is_empty() {
        status.push(
            row().child(
                button(
                    tk,
                    "set-be-details",
                    Variant::Link,
                    Size::Sm,
                    Some(if f.test_details {
                        &crate::icons::CHEVRON_DOWN
                    } else {
                        &crate::icons::CHEVRON_RIGHT
                    }),
                    &t("connections:add.core.details"),
                    true,
                )
                .expanded(f.test_details)
                .on_press(|a: &mut App| a.settings.backend.test_details ^= true),
            ),
        );
    }
    if !d.is_rpc && f.test_details && !f.test_log.trim().is_empty() {
        status.push(
            col()
                .w_full()
                .padding(tk.r(0.75))
                .radius(tk.r(0.375))
                .border(1.0, tk.border)
                .fill(tk.muted.alpha(0.3))
                .role("textbox")
                .label(t("settings:backendModal.testLogAria"))
                .read_only(true)
                .child(
                    text(core_rpc::details(&f.test_log, f.test == "ok"))
                        .font(tk.txs(400.0).mono().lh(tk.r(1.25)))
                        .color(tk.fg)
                        .wrap_anywhere(),
                ),
        );
    }
    if cert.available {
        // Offered only for an edited TLS backend; nothing is fetched until the dialog's Fetch.
        let hint = t(if cert.unsaved {
            "settings:certificateTrust.saveFirst"
        } else {
            match cert.problem {
                Some(certtrust::Problem::Changed) => "settings:certificateTrust.testChanged",
                Some(certtrust::Problem::Untrusted) => "settings:certificateTrust.testUntrusted",
                None => "settings:certificateTrust.rowHint",
            }
        });
        let enabled = !f.saving && !cert.unsaved;
        let problem = cert.problem;
        let check = button(
            tk,
            CERT_HOST.trigger,
            Variant::Outline,
            Size::Sm,
            None,
            &t("settings:certificateTrust.checkButton"),
            enabled,
        )
        .press_if(enabled, move |a: &mut App| {
            let Some(b) = a.settings.backend.initial.clone() else {
                return;
            };
            certtrust::open(a, &CERT_HOST, &b.id, &b.name, problem);
        });
        status.push(
            col()
                .w_full()
                .gap(tk.r(0.375))
                .pt(tk.r(0.5))
                .border_sides([1.0, 0.0, 0.0, 0.0], tk.border)
                .border_layout()
                .child(
                    text(t("settings:certificateTrust.rowLabel"))
                        .font(tk.tsm(500.0))
                        .color(tk.fg),
                )
                .child(muted(tk, hint))
                .child(row().w_full().pt(tk.r(0.25)).child(check)),
        );
    }
    if cert.expired {
        // Never offered: an expired certificate is refused pinned or not.
        status.push(cert_block(
            tk,
            muted(tk, t("settings:certificateTrust.expiredTest")),
            None,
        ));
    } else if cert.candidate {
        // A new backend: nothing is fetched until the dialog's Fetch certificate.
        let enabled = !f.saving && !testing;
        let problem = cert.failure;
        // Outline: Save stays the page's one primary (docs/buttons.md).
        let check = button(
            tk,
            CERT_HOST.trigger,
            Variant::Outline,
            Size::Sm,
            None,
            &t("settings:certificateTrust.checkButton"),
            enabled,
        )
        .press_if(enabled, move |a: &mut App| {
            let label = a.settings.backend.name.text.trim().to_owned();
            certtrust::open_candidate(a, &CERT_HOST, &label, problem);
        });
        let hint = t(match problem {
            Some(certtrust::Problem::Changed) => "settings:certificateTrust.testChanged",
            _ => "settings:certificateTrust.newBackendHint",
        });
        status.push(cert_block(tk, muted(tk, hint), Some(check)));
    } else if let Some(fingerprint) = &cert.pinned {
        status.push(cert_block(
            tk,
            muted(
                tk,
                tr(
                    "settings:certificateTrust.newBackendPinned",
                    &[("fingerprint", fingerprint)],
                ),
            )
            .wrap_anywhere(),
            None,
        ));
    }
    let mut side = vec![super::subpage::side_card(
        tk,
        "set-be-status",
        Some(t("common:field.status")),
        status,
    )];
    if !f.credentials_only && d.tp.net_kind != Net::Ln {
        side.push(super::subpage::side_card(
            tk,
            "set-be-privacy",
            None,
            vec![
                text(trust.label.clone())
                    .font(tk.tsm(600.0))
                    .color(posture_color(tk, trust.posture)),
                muted(tk, trust.note.clone()),
            ],
        ));
    }
    if !f.credentials_only
        && let Some(card) = f
            .initial
            .as_ref()
            .and_then(|b| super::nodecard::card(app, tk, b))
    {
        side.push(card);
    }
    if !f.credentials_only
        && let Some(b) = &f.initial
    {
        let del_label = tr(
            "settings:backendModal.deleteBackend",
            &[("name", &b.label())],
        );
        let del = button(
            tk,
            "set-be-delete",
            Variant::Outline,
            Size::Sm,
            None,
            &t("common:actions.delete"),
            f.deleting.is_none(),
        )
        .label(del_label.clone())
        .help(del_label)
        .press_if(f.deleting.is_none(), delete);
        let mut actions = row().w_full().gap(tk.r(0.5)).flex_wrap();
        // The list's state, not the form's copy: a default set here shows at once.
        let is_default = model::backends(app.read("ui.backends.settings.list"), None)
            .iter()
            .find(|x| x.id == b.id)
            .map_or(b.is_default, |x| x.is_default);
        if !is_default && b.net_kind != Net::Fx {
            let pending = app.settings.setting_default.as_deref() == Some(b.id.as_str());
            let enabled = app.settings.setting_default.is_none();
            let id = b.id.clone();
            actions = actions.child(
                button(
                    tk,
                    "set-be-default",
                    Variant::Outline,
                    Size::Sm,
                    None,
                    &t(if pending {
                        "settings:networkLayer.settingDefault"
                    } else {
                        "settings:networkLayer.setDefault"
                    }),
                    enabled,
                )
                .press_if(enabled, move |a| {
                    a.settings.setting_default = Some(id.clone());
                    send(
                        a,
                        "ui.backends.set_default",
                        json!({"name": id}),
                        "settings.set_default",
                    );
                }),
            );
        }
        side.push(actions.child(del));
    }
    certtrust::mount(app, tk, overlays, &CERT_HOST);

    // Footer bar: Delete left; Cancel and Save right.
    let ok = can_add(app, &d) && !f.saving && !testing;
    let save_label = t(if f.saving {
        "settings:backendModal.connecting"
    } else if f.test == "ok" || core_metadata_only(f, &d) {
        if d.editing {
            "settings:backendModal.saveBackend"
        } else {
            "settings:backendModal.addSyncBackend"
        }
    } else {
        "settings:backendModal.connectAndSave"
    });
    // Editing: the backend's own name as the title, its type and network as the subtitle.
    let (title, description) = match &f.initial {
        Some(b) if f.credentials_only => (b.label(), format!("Bitcoin Core RPC · {}", b.url)),
        Some(b) => (
            b.label(),
            format!(
                "{} · {}",
                d.preset
                    .map(|p| p.label.to_owned())
                    .unwrap_or_else(|| model::protocol_label(b).to_owned()),
                d.tp.label
            ),
        ),
        None => (
            t(&format!("{copy_key}.title")),
            t(&format!("{copy_key}.description")),
        ),
    };
    // Save may resume a pending navigation. Keep this revision fixed from
    // the connection test through the write, leaving Back and Cancel usable.
    if f.saving {
        body = body.inert();
        side = side.into_iter().map(El::inert).collect();
    }
    super::subpage::Parts {
        title,
        description: Some(description),
        head_extra: None,
        body,
        footer_left: None,
        aside: None,
        side,
        actions: vec![
            super::subpage::cancel_button(tk, "set-be-cancel", true),
            button(
                tk,
                "set-be-save",
                Variant::Default,
                Size::Sm,
                None,
                &save_label,
                ok,
            )
            .press_if(ok, save),
        ],
        scroll_key: "set-be-scroll".into(),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn setup_rpc_login_waits_for_both_fields_and_preserves_the_saved_endpoint() {
        let mut app = crate::app::tests::quiet_app();
        let b = model::backend_from_row(&json!({
            "name":"home-node", "kind":"bitcoinrpc", "chain":"bitcoin", "network":"main",
            "url":"https://core.example.org", "tor_proxy":"127.0.0.1:9050"
        }));
        open_rpc_credentials(&mut app, &b);
        assert!(app.settings.backend.credentials_only);
        assert!(!can_add(&app, &derive(&app)));
        app.settings.backend.auth_val = te("user");
        assert!(!can_add(&app, &derive(&app)));
        app.settings.backend.auth_val2 = te("synthetic");
        assert!(can_add(&app, &derive(&app)));
        let (kind, args, _) = test_request(&app, &derive(&app));
        assert_eq!(kind, "ui.backends.bitcoinrpc.test");
        assert_eq!(args["backend"], "home-node");
        assert_eq!(args["url"], b.url);
        assert_eq!(args["proxy"], "127.0.0.1:9050");
        assert_eq!(args["config"]["username"], "user");
        assert_eq!(args["config"]["password"], "synthetic");
        app.settings.backend.credentials_only = false;
        assert_eq!(test_request(&app, &derive(&app)).1, args);
    }

    #[test]
    fn local_rpc_tests_and_saves_only_the_cookie_path() {
        let mut app = crate::app::tests::quiet_app();
        let b = model::backend_from_row(&json!({
            "name":"home", "kind":"bitcoinrpc", "url":"http://127.0.0.1:8332"
        }));
        open_rpc_credentials(&mut app, &b);
        for invalid in [
            "",
            "__cookie__:secret",
            "relative/Bitcoin",
            "~/.bitcoin/wallet.dat",
        ] {
            app.settings.backend.auth_val = te(invalid);
            assert!(!can_add(&app, &derive(&app)));
        }
        app.settings.backend.auth_val = te("~/Core data");
        assert!(can_add(&app, &derive(&app)));
        assert!(!app.sent.iter().any(|(kind, _)| kind.ends_with(".test")));
        save(&mut app);
        let (kind, args) = app.sent.last().unwrap();
        assert_eq!(kind, "ui.backends.bitcoinrpc.test");
        let path = args["config"]["cookiefile"].as_str().unwrap().to_owned();
        assert_eq!(
            std::path::Path::new(&path),
            std::path::Path::new("~/Core data/.cookie")
        );
        assert!(args.get("backend").is_none());
        let tag = "settings.backend_test_rpc";
        let id = app
            .pending
            .iter()
            .find(|(_, (t, _, _))| *t == tag)
            .unwrap()
            .0
            .clone();
        app.deliver_as(
            tag,
            &id,
            Reply {
                kind: "ui.backends.bitcoinrpc.test".into(),
                ..crate::scene_reply(
                    json!({"reachable":true,"chain":"main","wallet_rpc":{"available":true}}),
                    None,
                )
            },
        );
        let (kind, payload) = app.sent.last().unwrap();
        assert_eq!(kind, "ui.backends.update");
        assert_eq!(payload["name"], "home");
        assert_eq!(payload["config"]["cookiefile"], path);
        for key in ["username", "password"] {
            assert!(payload["config"].get(key).is_none());
            assert!(payload["clear"].as_array().unwrap().contains(&json!(key)));
        }
    }

    #[test]
    fn only_a_successful_core_save_remembers_the_selected_route() {
        for success in [false, true] {
            let mut a = crate::app::tests::quiet_app();
            let args = json!({"name":"my-node","chain":"bitcoin","network":"main","kind":"bitcoinrpc","url":"http://127.0.0.1:8332","tor_proxy":"127.0.0.1:9050"});
            let kind = "ui.backends.create";
            let id = submit_save(&mut a, kind, args, None);
            assert!(a.prefs.core_connections.is_empty());
            let mut r = Reply {
                kind: kind.into(),
                ..crate::scene_reply(json!({}), None)
            };
            if !success {
                r.error = Some("failed".into());
            }
            a.deliver_as("settings.backend_save", &id, r);
            assert_eq!(a.prefs.core_connections.len(), usize::from(success));
        }
    }

    #[test]
    fn reconnecting_core_keeps_the_authenticated_proxy_for_testing_and_status() {
        for proxy in ["redacted@proxy.local:9050", "socks5://redacted@[::1]:9050"] {
            let mut a = crate::app::tests::quiet_app();
            let row = json!({
                "name":"home", "kind":"bitcoinrpc", "chain":"bitcoin", "network":"main",
                "url":"https://core.example.org", "tor_proxy":proxy,
                "has_username":true, "has_password":true
            });
            let expected = crate::core_status::selection(&a, &row).unwrap();
            crate::core_status::connected(&mut a, Some(expected));
            let routes = std::mem::take(&mut a.prefs.core_connections);
            open_edit(&mut a, &model::backend_from_row(&row));
            a.settings.backend.auth_val2 = te("replacement");
            let (_, args, _) = test_request(&a, &derive(&a));
            assert_eq!(args["backend"], "home");
            assert!(args.get("proxy").is_none());
            assert_eq!(args["config"]["password"], "replacement");
            save_now(&mut a);
            let (kind, payload) = a.sent.last().unwrap();
            assert_eq!(kind, "ui.backends.update");
            assert!(payload.get("tor_proxy").is_none());
            let id = a
                .pending
                .iter()
                .find(|(_, (tag, _, _))| *tag == "settings.backend_save")
                .unwrap()
                .0
                .clone();
            a.deliver_as(
                "settings.backend_save",
                &id,
                Reply {
                    kind: "ui.backends.update".into(),
                    ..crate::scene_reply(row.clone(), None)
                },
            );
            assert_eq!(a.prefs.core_connections, routes);

            open_edit(&mut a, &model::backend_from_row(&row));
            a.settings.backend.proxy_host = te("another.local");
            assert!(preserved_proxy(&a.settings.backend).is_none());
            assert_eq!(
                test_request(&a, &derive(&a)).1["proxy"],
                "another.local:9050"
            );
            a.settings.backend.use_proxy = false;
            assert!(preserved_proxy(&a.settings.backend).is_none());
        }
    }

    #[test]
    fn offline_core_edits_preserve_the_saved_transport_and_never_grant_status() {
        for row in [
            json!({"name":"kassiber-core","kind":"bitcoinrpc","url":"http://127.0.0.1:38329","has_cookiefile":true}),
            json!({"name":"home","kind":"bitcoinrpc","url":"https://my.node","has_username":true,
                "has_password":true,"tor_proxy":"redacted@proxy.local:9050"}),
        ] {
            let mut a = crate::app::tests::quiet_app();
            a.reads.insert(
                "ui.network.offline".into(),
                crate::scene_reply(json!({"offline":true}), None),
            );
            let b = model::backend_from_row(&row);
            open_edit(&mut a, &b);
            a.settings.backend.name = te("Home");
            a.settings.backend.parallel = "2".into();
            assert!(can_add(&a, &derive(&a)));
            a.settings.backend.url = te("https://another.example");
            assert!(!can_add(&a, &derive(&a)));
            a.settings.backend.url = te(&b.url);
            a.settings.backend.auth_val = te("replacement");
            assert!(!can_add(&a, &derive(&a)));
            a.settings.backend.auth_val = te("");
            a.sent.clear();
            save(&mut a);
            assert_eq!(a.sent.len(), 1);
            let (kind, args) = &a.sent[0];
            assert_eq!(kind, "ui.backends.update");
            assert_eq!(args["name"], b.id);
            assert_eq!(args["config"]["display_name"], "Home");
            assert_eq!(args["config"]["parallel_wallets"], 2);
            assert!(args.get("url").is_none() && args.get("tor_proxy").is_none());
            assert!(a.settings.backend_saves.last().unwrap().core.is_none());
        }
    }

    #[test]
    fn saved_rpc_cookie_never_follows_a_new_origin_or_proxy() {
        let mut a = crate::app::tests::quiet_app();
        for (url, proxy) in [
            ("https://mempool.space/api", ""),
            ("http://127.0.0.1:8332", "127.0.0.1:9050"),
            ("http://other.example:8332", ""),
        ] {
            let b = model::backend_from_row(&json!({
                "name":"home", "kind":"bitcoinrpc", "url":url, "tor_proxy":proxy,
                "has_cookiefile":true, "has_username":true, "has_password":true
            }));
            open_edit(&mut a, &b);
            assert!(derive(&a).is_rpc);
            assert_eq!(a.settings.backend.test, "idle");
            let before = a.sent.len();
            test_connection(&mut a);
            save(&mut a);
            rpc::find(&mut a);
            assert_eq!(a.sent.len(), before);
            a.settings.backend.url = te("http://127.0.0.1:8332");
            a.settings.backend.use_proxy = false;
            assert!(!can_add(&a, &derive(&a)));
            a.settings.backend.auth_val = te("~/Core/.cookie");
            assert!(can_add(&a, &derive(&a)));
            let (_, args, _) = test_request(&a, &derive(&a));
            assert!(args.get("backend").is_none());
            assert!(args.get("proxy").is_none());
        }
    }

    #[test]
    fn typed_rpc_login_does_not_follow_an_endpoint_change() {
        let mut a = crate::app::tests::quiet_app();
        open_edit(
            &mut a,
            &model::backend_from_row(&json!({
                "name":"home", "kind":"bitcoinrpc", "url":"http://127.0.0.1:8332",
                "has_username":true, "has_password":true
            })),
        );
        a.settings.backend.auth_val = te("user");
        a.settings.backend.auth_val2 = te("test");
        a.settings.backend.url = te("https://node.example");
        rpc::endpoint_changed(&mut a);
        assert!(a.settings.backend.auth_val.text.is_empty());
        assert!(a.settings.backend.auth_val2.text.is_empty());
        assert!(!can_add(&a, &derive(&a)));
    }

    #[test]
    fn rpc_edit_preserves_a_hidden_cookie_until_basic_auth_replaces_it() {
        let mut app = crate::app::tests::quiet_app();
        let b = model::backend_from_row(&json!({
            "name":"home", "kind":"bitcoinrpc", "url":"http://localhost:18443", "has_cookiefile":true
        }));
        open_edit(&mut app, &b);
        assert_eq!(app.settings.backend.auth, "cookiefile");
        assert!(app.settings.backend.auth_val.text.is_empty());
        assert!(can_add(&app, &derive(&app)));
        assert_eq!(test_request(&app, &derive(&app)).1["backend"], "home");
        save_now(&mut app);
        let payload = &app.sent.last().unwrap().1;
        assert!(payload["config"].get("cookiefile").is_none());
        assert!(
            !payload["clear"]
                .as_array()
                .unwrap()
                .contains(&json!("cookiefile"))
        );

        open_edit(&mut app, &b);
        app.settings.backend.url = te("http://localhost:8332");
        assert!(!can_add(&app, &derive(&app)));
        app.settings.backend.auth_val = te("~/.bitcoin/.cookie");
        app.settings.backend.url = te("http://192.168.1.1:8332");
        assert!(!can_add(&app, &derive(&app)));
        app.settings.backend.url = te(&b.url);
        app.settings.backend.use_proxy = true;
        assert!(!login_complete(&app.settings.backend, &derive(&app)));
        app.settings.backend.use_proxy = false;
        choose_auth(&mut app.settings.backend, "basic");
        assert!(!can_add(&app, &derive(&app)));
        assert!(app.settings.backend.auth_val.text.is_empty());
        app.settings.backend.auth_val = te("user");
        app.settings.backend.auth_val2 = te("synthetic");
        save(&mut app);
        let (kind, args) = app.sent.last().unwrap();
        assert_eq!(kind, "ui.backends.bitcoinrpc.test");
        assert!(args.get("backend").is_none());
        assert_eq!(args["config"]["username"], "user");
        assert!(args["config"].get("cookiefile").is_none());
        save_now(&mut app);
        assert!(
            app.sent.last().unwrap().1["clear"]
                .as_array()
                .unwrap()
                .contains(&json!("cookiefile"))
        );
    }

    /// A Core backend on a non-preset URL edits as `custom`; its credentials stay part of the
    /// form, so saving a name change doesn't clear them.
    #[test]
    fn a_custom_url_core_backend_keeps_its_credentials_in_the_form() {
        let mut app = crate::app::tests::quiet_app();
        let b = crate::settings::model::Backend {
            id: "core".into(),
            name: "My node".into(),
            url: "http://10.0.0.5:8332".into(),
            kind: Some("bitcoinrpc".into()),
            auth: "basic".into(),
            username: Some("rpcuser".into()),
            ..Default::default()
        };
        open_edit(&mut app, &b);
        assert!(derive(&app).show_auth);
    }

    fn bind(app: &mut App, network: &str) {
        app.reads.insert(
            "ui.networks.binding".into(),
            Reply {
                kind: "ui.networks.binding".into(),
                data: json!({"state": "bound", "domains": [{"chain": "bitcoin", "network": network}]}),
                error: None,
                error_detail: Value::Null,
                elapsed: Default::default(),
            },
        );
    }

    /// Preset ids are unique, every preset names a network its type can serve, and public
    /// Electrum presets are TLS endpoints the Electrum client can reach.
    #[test]
    fn presets_are_well_formed() {
        let mut ids = std::collections::BTreeSet::new();
        for tp in &TYPES {
            for p in tp.presets {
                assert!(ids.insert(p.id), "duplicate preset id {}", p.id);
                let nets: &[&str] = match tp.net_kind {
                    Net::Liquid => &["liquidv1"],
                    _ => &["main", "test", "testnet4", "signet"],
                };
                assert!(nets.contains(&p.network), "{} on {}", p.id, p.network);
                if p.public && p.protocol == "electrum" {
                    let (host, port, ssl) = parse_electrum(p.url);
                    assert!(ssl && !host.is_empty() && !port.is_empty(), "{}", p.url);
                    assert_eq!(electrum_url(&host, &port, ssl), p.url);
                }
            }
        }
    }

    /// Setup offers the mainnet public servers a first sync can reach as they are: not the
    /// built-in pair it offers as one choice, nor the self-signed ones.
    #[test]
    fn setup_offers_public_mainnet_bitcoin_servers() {
        let urls: Vec<&str> = setup_servers().iter().map(|p| p.url).collect();
        assert_eq!(
            urls,
            [
                "ssl://electrum.blockstream.info:50002",
                "ssl://electrum.emzy.de:50002",
                "https://mempool.space/api",
                "https://blockstream.info/api",
            ]
        );
        for p in setup_servers() {
            assert!(
                p.public && p.network == "main",
                "{} is public mainnet",
                p.id
            );
            assert!(matches!(p.protocol, "electrum" | "esplora"), "{}", p.id);
        }
        assert!(setup_server("electrum-c3soft").is_none());
        assert!(setup_server("electrum").is_none());
        assert_eq!(
            setup_server("esplora-blockstream").map(|p| p.protocol),
            Some("esplora")
        );
    }

    #[test]
    fn pasted_electrum_endpoint_is_tested_once_with_the_selected_transport() {
        let mut app = crate::app::tests::quiet_app();
        open_add(&mut app, Some("bitcoin"));
        bind(&mut app, "main");
        app.settings.backend.source = "custom";
        apply_preset(&mut app);
        for host in [
            "node.example",
            "ssl://node.example",
            "node.example:50002",
            "ssl://node.example:50002",
        ] {
            app.settings.backend.e_host = te(host);
            let d = derive(&app);
            assert_eq!(d.effective_url, "ssl://node.example:50002");
            assert_eq!(test_request(&app, &d).1["url"], d.effective_url);
        }
        for host in [
            "tcp://node.example",
            "node.example:50001",
            "ssl://a@b",
            "ssl://ssl://node.example",
            "https://node.example",
            "node.example/path",
        ] {
            app.settings.backend.e_host = te(host);
            assert!(derive(&app).effective_url.is_empty());
        }
    }

    #[test]
    fn explicit_onion_transport_and_port_survive_settings_defaults() {
        let mut app = crate::app::tests::quiet_app();
        open_add(&mut app, Some("bitcoin"));
        bind(&mut app, "main");
        app.settings.backend.source = "custom";
        apply_preset(&mut app);
        for host in [
            "ssl://example.onion:50002",
            "example.onion:50002",
            "ssl://example.onion",
        ] {
            app.settings.backend.e_host = te(host);
            fixup(&mut app);
            assert!(app.settings.backend.use_proxy);
            assert_eq!(derive(&app).effective_url, "ssl://example.onion:50002");
        }
        app.settings.backend.e_host = te("example.onion");
        fixup(&mut app);
        assert_eq!(derive(&app).effective_url, "tcp://example.onion:50001");
    }

    /// A new backend on a testnet book moves to a testnet server once the binding arrives and
    /// can be saved from the list; a regtest book still needs a custom backend.
    #[test]
    fn a_testnet_book_gets_a_testnet_server() {
        let mut app = crate::app::tests::quiet_app();
        open_add(&mut app, Some("bitcoin"));
        assert_eq!(app.settings.backend.preset, "electrum");
        bind(&mut app, "test");
        assert!(fixup(&mut app));
        let f = &app.settings.backend;
        assert_eq!(f.preset, "electrum-blockstream-testnet3");
        assert_eq!(f.e_host.text, "electrum.blockstream.info");
        assert_eq!(f.e_port.text, "60002");
        let d = derive(&app);
        assert!(!d.blocked);
        assert_eq!(d.effective_url, "ssl://electrum.blockstream.info:60002");
        assert!(!fixup(&mut app), "settled");

        let mut app = crate::app::tests::quiet_app();
        open_add(&mut app, Some("bitcoin"));
        bind(&mut app, "regtest");
        assert!(!fixup(&mut app));
        assert!(derive(&app).blocked);
    }
}

#[cfg(test)]
mod new_backend_certificate_tests {
    use super::*;

    const FP: &str = "81:4C:F5:98:8C:BF:B3:07:03:EA:D7:34:00:E1:33:39:A2:A4:53:E6:CE:4E:5F:FF:68:DD:8D:9C:5B:17:89:6A";
    const UNTRUSTED: &str = "Connection failed: The server's TLS certificate is not signed by an authority Kassiber trusts";
    const EXPIRED: &str = "Connection failed: The server's TLS certificate has expired";

    fn reply(kind: &str, data: Value) -> Reply {
        Reply {
            kind: kind.into(),
            data,
            error: None,
            error_detail: Value::Null,
            elapsed: Default::default(),
        }
    }

    /// A main-network book's Add backend form on the emzy.de preset (a self-signed server).
    fn emzy() -> App {
        let mut app = crate::app::tests::quiet_app();
        open_add(&mut app, Some("bitcoin"));
        app.reads.insert(
            "ui.networks.binding".into(),
            reply(
                "ui.networks.binding",
                json!({"state": "bound", "domains": [{"chain": "bitcoin", "network": "main"}]}),
            ),
        );
        fixup(&mut app);
        app.settings.backend.preset = "electrum-emzy".into();
        apply_preset(&mut app);
        app
    }

    #[test]
    fn liquid_server_save_only_resumes_the_requesting_wallet_on_success() {
        for case in ["success", "failed", "closed", "settings"] {
            let mut a = crate::app::tests::quiet_app();
            a.locked = false;
            a.onboarding.identity = Some(Default::default());
            a.navigate("/settings/liquid#addBackend");
            a.settings.backend.return_to_liquid_wallet = case != "settings";
            let id = submit_save(&mut a, "ui.backends.create", json!({}), None);
            if case == "closed" {
                super::super::subpage::close_page(&mut a);
            }
            a.deliver_as(
                "settings.backend_save",
                &id,
                crate::scene_reply(json!({}), (case == "failed").then_some("Failed")),
            );
            assert_eq!(a.ov.add_open, case == "success", "{case}");
            assert_eq!(super::super::showing(&a), case != "success", "{case}");
            if a.ov.add_open {
                assert_eq!(a.ov.add_selected, Some("liquid-descriptor"));
            }
            assert!(a.sent.iter().all(|(kind, _)| kind != "ui.wallets.create"));
        }
    }

    #[test]
    fn failed_http_test_reports_status_instead_of_sample_size() {
        let log = "< HTTP 403 Forbidden\n< content-type: text/plain\n< body: 15 bytes sampled";
        assert_eq!(
            test_failure_reason(log).as_deref(),
            Some(t("connections:add.core.denied").as_str())
        );
        assert_eq!(test_failure_reason(" \n"), None);
    }

    #[test]
    fn unchanged_preset_waits_for_connect_and_save_unless_explicitly_cancelled() {
        use crate::native::intent::Intent;
        use crate::settings::subpage::{self, After};
        for case in ["success", "test failed", "write failed", "cancel"] {
            let mut app = emzy();
            app.onboarding.identity = Some(Default::default());
            app.shell.settings_open = true;
            app.reads.insert(
                "ui.profiles.snapshot".into(),
                reply("ui.profiles.snapshot", json!({"activeProfileId":"p"})),
            );
            subpage::rebase(&mut app);
            assert_eq!(subpage::changes(&app), 0);
            save(&mut app);
            let request = |a: &App, tag: &str| {
                a.pending
                    .iter()
                    .find(|(_, (t, _, _))| *t == tag)
                    .unwrap()
                    .0
                    .clone()
            };
            let tag = "settings.backend_test_electrum";
            let id = request(&app, tag);
            subpage::leave(&mut app, After::Native(Intent::Action("process-journals")));
            let mut tx = rune::Tx::default();
            subpage::poll(&mut app, &mut tx);
            assert!(app.settings.backend.open && app.settings.backend.save_after_test);
            assert!(!app.busy.processing);
            if case == "cancel" {
                subpage::leave(&mut app, After::Back);
                assert_eq!(
                    app.toasts.last().unwrap().title,
                    t("settings:backendModal.saveCancelled")
                );
            }
            app.deliver_as(
                tag,
                &id,
                reply(
                    "ui.backends.electrum.test",
                    json!({"ok":case != "test failed", "logs":["Opening connection", "Certificate expired", " "]}),
                ),
            );
            subpage::poll(&mut app, &mut tx);
            if matches!(case, "cancel" | "test failed") {
                assert!(
                    !app.sent
                        .iter()
                        .any(|(kind, _)| kind == "ui.backends.create")
                );
            } else {
                assert!(!app.busy.processing);
                let id = request(&app, "settings.backend_save");
                app.deliver_as(
                    "settings.backend_save",
                    &id,
                    crate::scene_reply(json!({}), (case == "write failed").then_some("Failed")),
                );
                subpage::poll(&mut app, &mut tx);
            }
            assert_eq!(app.busy.processing, case != "cancel", "{case}");
            if case.ends_with("failed") {
                let toast = app
                    .toasts
                    .iter()
                    .find(|toast| toast.tone == ToastTone::Error)
                    .unwrap();
                let reason = if case == "test failed" {
                    t("settings:backendModal.certificateExpired")
                } else {
                    t("connections:add.core.saveFailed")
                };
                assert_eq!(toast.body.as_ref(), Some(&reason));
            }
        }
    }

    /// The daemon's answer to the dialog's running request, delivered as the app does. The test
    /// app has no daemon (its own send fails at once and that answer is dropped with the ticket
    /// replaced here), so the answer comes from a request registered in its place.
    fn deliver(app: &mut App, tag: &'static str, kind: &str, data: Value) {
        let id = hold(app, kind, tag);
        crate::app::tests::answer(app, &id, kind, data);
        app.pump();
    }

    /// Registers the request the dialog waits for and gives the dialog its ticket.
    fn hold(app: &mut App, kind: &str, tag: &'static str) -> String {
        let (id, ticket) = crate::app::tests::inject_ticket(app, kind, tag);
        app.settings.backend.cert.ticket = Some(ticket);
        id
    }

    fn certificate_requests(app: &App) -> Vec<(String, Value)> {
        app.sent
            .iter()
            // Requests the test registers in the daemon's place carry no arguments.
            .filter(|(k, args)| k.starts_with("ui.backends.certificate.") && !args.is_null())
            .cloned()
            .collect()
    }

    fn fail_test(app: &mut App, line: &str) {
        let f = &mut app.settings.backend;
        f.test = "fail";
        f.test_log = format!("Opening Electrum connection to ssl://electrum.emzy.de:50002\n{line}");
    }

    fn emzy_candidate() -> certtrust::Candidate {
        certtrust::Candidate {
            kind: "electrum".into(),
            url: "ssl://electrum.emzy.de:50002".into(),
            proxy: None,
        }
    }

    #[test]
    fn core_tls_errors_offer_review_only_for_pinnable_certificates() {
        use certtrust::Problem;
        let mut app = emzy();
        let f = &mut app.settings.backend;
        f.source = "custom";
        f.preset = "core".into();
        f.url = te("https://core.example.org");
        choose_auth(f, "basic");
        f.auth_val = te("user");
        f.auth_val2 = te("private");
        for (code, problem, key) in [
            (
                "tls_certificate_untrusted",
                Some(Problem::Untrusted),
                "settings:backendModal.certificateUntrusted",
            ),
            (
                "tls_certificate_changed",
                Some(Problem::Changed),
                "settings:backendModal.certificateChanged",
            ),
            (
                "tls_certificate_expired",
                None,
                "settings:backendModal.certificateExpired",
            ),
            ("network_error", None, "onboarding:connections.rpcFailed"),
        ] {
            test_connection(&mut app);
            let r = reply(
                "ui.backends.bitcoinrpc.test",
                json!({"reachable":false, "error":{"code":code,"message":UNTRUSTED}}),
            );
            on_reply(&mut app, "settings.backend_test_rpc", &r);
            let row = cert_row(&app, &derive(&app));
            assert_eq!(row.failure, problem, "{code}");
            assert_eq!(row.candidate, problem.is_some(), "{code}");
            assert_eq!(row.expired, code == "tls_certificate_expired");
            assert_eq!(app.settings.backend.test_log, t(key));
            assert!(certificate_requests(&app).is_empty());
        }
        test_connection(&mut app);
        let mut r = reply("ui.backends.bitcoinrpc.test", Value::Null);
        r.error = Some("private".into());
        r.error_detail = json!({"code":"tls_certificate_untrusted"});
        on_reply(&mut app, "settings.backend_test_rpc", &r);
        let row = cert_row(&app, &derive(&app));
        assert!(row.candidate);
        certtrust::open_candidate(&mut app, &CERT_HOST, "home", row.failure);
        assert!(certificate_requests(&app).is_empty());
        certtrust::fetch(&mut app, &CERT_HOST);
        let sent = certificate_requests(&app);
        assert_eq!(sent.len(), 1);
        assert_eq!(sent[0].0, "ui.backends.certificate.fetch");
        assert_eq!(sent[0].1["kind"], "bitcoinrpc");
        assert_eq!(sent[0].1["url"], "https://core.example.org");
        assert!(!sent[0].1.to_string().contains("private"));
        reset_test(&mut app.settings.backend);
        assert!(!cert_row(&app, &derive(&app)).candidate);
    }

    /// Fetch, review, then trust; returns the app after the daemon confirmed the trust.
    fn trusted(app: &mut App) {
        certtrust::fetch(app, &CERT_HOST);
        deliver(
            app,
            "settings.cert_fetch",
            "ui.backends.certificate.fetch",
            json!({"backend": null, "host": "electrum.emzy.de", "port": 50002, "fingerprint_sha256": FP, "self_signed": true, "names": ["electrum.emzy.de"], "revision": "5f".repeat(32)}),
        );
        assert_eq!(app.settings.backend.cert.phase, certtrust::Phase::Review);
        certtrust::trust(app, &CERT_HOST);
        deliver(
            app,
            "settings.cert_trust",
            "ui.backends.certificate.trust",
            json!({"backend": null, "host": "electrum.emzy.de", "port": 50002, "fingerprint_sha256": FP, "names": ["electrum.emzy.de"], "trusted": true, "certificate": "/d/certificates/814c.pem"}),
        );
    }

    /// A new backend whose test failed on an untrusted certificate offers the trust step; the
    /// fetch and trust name the form's endpoint, never a saved backend, and only the presses send
    /// them. The trusted pin becomes the form's certificate and the test runs again with it.
    #[test]
    fn a_new_backends_untrusted_certificate_is_trusted_only_through_the_dialog() {
        let mut app = emzy();
        let d = derive(&app);
        assert_eq!(candidate(&app, &d), Some(emzy_candidate()));
        assert!(!cert_row(&app, &d).candidate, "not before a test failed");
        fail_test(&mut app, UNTRUSTED);
        let row = cert_row(&app, &derive(&app));
        assert!(row.candidate && !row.available && !row.expired);
        assert_eq!(row.failure, Some(certtrust::Problem::Untrusted));

        // Opening the dialog contacts nothing.
        certtrust::open_candidate(&mut app, &CERT_HOST, "emzy", row.failure);
        assert!(app.settings.backend.cert.open);
        assert_eq!(app.settings.backend.cert.candidate, Some(emzy_candidate()));
        assert!(certificate_requests(&app).is_empty());

        trusted(&mut app);
        let sent = certificate_requests(&app);
        assert_eq!(sent.len(), 2);
        assert_eq!(sent[0].0, "ui.backends.certificate.fetch");
        assert_eq!(sent[0].1["url"], "ssl://electrum.emzy.de:50002");
        assert_eq!(sent[0].1["kind"], "electrum");
        assert!(sent[0].1.get("name").is_none() && sent[0].1.get("proxy").is_none());
        assert_eq!(sent[1].0, "ui.backends.certificate.trust");
        assert_eq!(sent[1].1["fingerprint"], FP);
        assert_eq!(sent[1].1["revision"], "5f".repeat(32));
        assert_eq!(sent[1].1["url"], "ssl://electrum.emzy.de:50002");

        let st = &app.settings.backend.cert;
        assert_eq!(st.phase, certtrust::Phase::Done);
        assert_eq!(st.presented.as_ref().unwrap().names, ["electrum.emzy.de"]);
        let f = &app.settings.backend;
        assert_eq!(f.certificate.text, "/d/certificates/814c.pem");
        assert!(!f.trust_ssl, "never the blanket trust switch");
        assert_eq!(f.test, "testing", "the test runs again with the pin");
        let (kind, args) = app.sent.last().unwrap();
        assert_eq!(kind, "ui.backends.electrum.test");
        assert_eq!(args["certificate"], "/d/certificates/814c.pem");
        assert_eq!(args["trust_self_signed"], false);
        assert_eq!(
            cert_row(&app, &derive(&app)).pinned.as_deref(),
            Some(FP),
            "the form shows what it pinned"
        );

        // Save stores the pin with the new backend.
        save_now(&mut app);
        let (kind, payload) = app.sent.last().unwrap();
        assert_eq!(kind, "ui.backends.create");
        assert_eq!(
            payload
                .to_string()
                .matches("/d/certificates/814c.pem")
                .count(),
            1,
            "{payload}"
        );
    }

    /// Trust sends the form as it is now, so the daemon refuses an endpoint edited since the
    /// review; a trust confirmed for another endpoint is not adopted by the form.
    #[test]
    fn the_trust_step_is_bound_to_the_endpoint_reviewed() {
        let mut app = emzy();
        fail_test(&mut app, UNTRUSTED);
        certtrust::open_candidate(&mut app, &CERT_HOST, "emzy", None);
        certtrust::fetch(&mut app, &CERT_HOST);
        deliver(
            &mut app,
            "settings.cert_fetch",
            "ui.backends.certificate.fetch",
            json!({"fingerprint_sha256": FP, "revision": "5f".repeat(32)}),
        );
        app.settings.backend.e_host = te("other.example");
        certtrust::trust(&mut app, &CERT_HOST);
        let (kind, args) = certificate_requests(&app).pop().unwrap();
        assert_eq!(kind, "ui.backends.certificate.trust");
        assert_eq!(args["url"], "ssl://other.example:50002");
        deliver(
            &mut app,
            "settings.cert_trust",
            "ui.backends.certificate.trust",
            json!({"fingerprint_sha256": FP, "trusted": true, "certificate": "/d/certificates/814c.pem"}),
        );
        let f = &app.settings.backend;
        assert!(f.certificate.text.is_empty(), "not the reviewed endpoint");
        assert!(f.pinned.is_none());
    }

    /// A confirmed pin belongs to the endpoint it was reviewed for: changing the host, the port or
    /// the proxy drops it from the form (with the trusted-fingerprint line) before anything is
    /// tested or saved with it.
    #[test]
    fn a_pin_is_dropped_when_the_endpoint_or_proxy_changes() {
        let edits: [fn(&mut BackendForm); 3] = [
            |f| f.e_host = te("other.example"),
            |f| f.e_port = te("50003"),
            |f| {
                f.use_proxy = true;
                f.proxy_host = te("127.0.0.1");
                f.proxy_port = te("9050");
            },
        ];
        for (i, edit) in edits.iter().enumerate() {
            let mut app = emzy();
            fail_test(&mut app, UNTRUSTED);
            certtrust::open_candidate(&mut app, &CERT_HOST, "emzy", None);
            trusted(&mut app);
            certtrust::close(&mut app, &CERT_HOST);
            assert!(app.settings.backend.pinned.is_some());
            app.settings.backend.source = "custom";
            edit(&mut app.settings.backend);
            // The press itself drops it, even before a frame ran the fixup.
            let before = app.sent.len();
            test_connection(&mut app);
            let f = &app.settings.backend;
            assert!(f.pinned.is_none(), "edit {i}");
            assert!(f.certificate.text.is_empty(), "edit {i}");
            assert!(cert_row(&app, &derive(&app)).pinned.is_none(), "edit {i}");
            let tests: Vec<&(String, Value)> = app.sent[before..]
                .iter()
                .filter(|(k, _)| k.ends_with(".test"))
                .collect();
            assert!(
                tests
                    .iter()
                    .all(|(_, args)| args.get("certificate").is_none()),
                "edit {i}: {tests:?}"
            );
        }
        // The frame fixup drops it too, and an unchanged form keeps it.
        let mut app = emzy();
        fail_test(&mut app, UNTRUSTED);
        certtrust::open_candidate(&mut app, &CERT_HOST, "emzy", None);
        trusted(&mut app);
        assert!(!fixup(&mut app));
        assert!(app.settings.backend.pinned.is_some());
        app.settings.backend.e_port = te("50003");
        assert!(fixup(&mut app));
        assert!(app.settings.backend.pinned.is_none());
        assert!(app.settings.backend.certificate.text.is_empty());
    }

    /// With the proxy switched on but its port (or host) blank, nothing connects: Test, Save and
    /// the certificate check are blocked, with a reason, instead of going direct.
    #[test]
    fn an_incomplete_proxy_blocks_every_connection() {
        let mut app = emzy();
        fail_test(&mut app, UNTRUSTED);
        let f = &mut app.settings.backend;
        f.use_proxy = true;
        f.proxy_host = te("127.0.0.1");
        f.proxy_port = te("");
        let d = derive(&app);
        assert!(d.proxy_incomplete);
        assert!(!can_add(&app, &d));
        assert_eq!(candidate(&app, &d), None, "no Fetch or Trust");
        assert!(!cert_row(&app, &d).candidate, "no Check certificate");
        let before = app.sent.len();
        test_connection(&mut app);
        save(&mut app);
        assert_eq!(app.sent.len(), before, "nothing was sent");
        assert!(!app.settings.backend.saving);
        // A dialog opened before the port was cleared cannot fetch either.
        app.settings.backend.proxy_port = te("9050");
        certtrust::open_candidate(&mut app, &CERT_HOST, "emzy", None);
        app.settings.backend.proxy_port = te("");
        certtrust::fetch(&mut app, &CERT_HOST);
        assert_eq!(app.sent.len(), before);
        assert_eq!(app.settings.backend.cert.phase, certtrust::Phase::Error);
        for l in [crate::i18n::Lang::En, crate::i18n::Lang::De] {
            crate::i18n::set_lang(l);
            let key = "settings:backendModal.proxyIncomplete";
            assert_ne!(t(key), key);
        }
        crate::i18n::set_lang(crate::i18n::Lang::En);
    }

    /// A Trust answer that arrives after the form was discarded (or the book switched) reaches
    /// nobody: no pin in a form, no re-test from a hidden page.
    #[test]
    fn a_late_trust_answer_after_the_form_closed_reaches_nobody() {
        for reset in [false, true] {
            let mut app = emzy();
            fail_test(&mut app, UNTRUSTED);
            certtrust::open_candidate(&mut app, &CERT_HOST, "emzy", None);
            certtrust::fetch(&mut app, &CERT_HOST);
            deliver(
                &mut app,
                "settings.cert_fetch",
                "ui.backends.certificate.fetch",
                json!({"fingerprint_sha256": FP, "revision": "5f".repeat(32)}),
            );
            certtrust::trust(&mut app, &CERT_HOST);
            let id = hold(
                &mut app,
                "ui.backends.certificate.trust",
                "settings.cert_trust",
            );
            if reset {
                app.reset_book_state();
            } else {
                // Another Settings section from the native menu, the form discarded.
                crate::settings::subpage::close_page(&mut app);
            }
            assert!(app.settings.backend.cert.ticket.is_none(), "reset {reset}");
            let before = app.sent.len();
            crate::app::tests::answer(
                &mut app,
                &id,
                "ui.backends.certificate.trust",
                json!({"fingerprint_sha256": FP, "trusted": true, "certificate": "/d/certificates/814c.pem"}),
            );
            app.pump();
            let f = &app.settings.backend;
            assert!(
                f.pinned.is_none() && f.certificate.text.is_empty(),
                "reset {reset}"
            );
            assert!(
                !app.sent[before..]
                    .iter()
                    .any(|(k, _)| k.starts_with("ui.backends.") && k.ends_with(".test")),
                "reset {reset}: no re-test"
            );
        }
    }

    /// An expired certificate is named, and trust is not offered: it would not help.
    #[test]
    fn an_expired_certificate_is_named_and_not_offered_for_trust() {
        let mut app = emzy();
        fail_test(&mut app, EXPIRED);
        let row = cert_row(&app, &derive(&app));
        assert!(row.expired);
        assert!(!row.candidate);
        assert_eq!(row.failure, None);
    }

    /// Only a TLS form with verification on is a candidate: plaintext, the blanket trust switch,
    /// and an edited (saved) backend are not.
    #[test]
    fn only_new_tls_forms_with_verification_are_candidates() {
        let mut app = emzy();
        app.settings.backend.trust_ssl = true;
        assert_eq!(candidate(&app, &derive(&app)), None);
        app.settings.backend.trust_ssl = false;
        app.settings.backend.source = "custom";
        app.settings.backend.e_host = te("node.local");
        app.settings.backend.e_ssl = false;
        assert_eq!(candidate(&app, &derive(&app)), None);
        app.settings.backend.e_ssl = true;
        app.settings.backend.use_proxy = true;
        app.settings.backend.proxy_host = te("127.0.0.1");
        app.settings.backend.proxy_port = te("9050");
        assert_eq!(
            candidate(&app, &derive(&app)).and_then(|c| c.proxy),
            Some("127.0.0.1:9050".into())
        );

        let mut app = crate::app::tests::quiet_app();
        let b = crate::settings::model::Backend {
            id: "home".into(),
            name: "Home".into(),
            url: "ssl://node.local:50002".into(),
            kind: Some("electrum".into()),
            ..Default::default()
        };
        open_edit(&mut app, &b);
        assert_eq!(candidate(&app, &derive(&app)), None);
        // A saved backend's dialog never sends a candidate.
        certtrust::open(&mut app, &CERT_HOST, "home", "Home", None);
        certtrust::fetch(&mut app, &CERT_HOST);
        let (_, args) = certificate_requests(&app).pop().unwrap();
        assert_eq!(args, json!({"name": "home"}));
    }
}

#[cfg(test)]
mod stale_test_tests {
    use super::*;

    /// "Connect and save" tested endpoint A; the form changed before A answered: A's success
    /// is no result for the current values and saves nothing.
    #[test]
    fn an_earlier_values_test_saves_nothing() {
        let mut app = crate::app::tests::quiet_app();
        let (id, ticket) = app.send_ticket_id(
            "ui.backends.http.test",
            json!({"url":"A"}),
            "settings.backend_test_http",
        );
        let f = &mut app.settings.backend;
        f.test_run = Some((ticket, "ui.backends.http.test{\"url\":\"A\"}".into()));
        f.test = "testing";
        f.save_after_test = true;
        f.saving = true;
        let ok = Reply {
            kind: "ui.backends.http.test".into(),
            data: json!({"ok": true}),
            error: None,
            error_detail: Value::Null,
            elapsed: Default::default(),
        };
        app.deliver_as("settings.backend_test_http", &id, ok);
        let f = &app.settings.backend;
        assert_eq!(f.test, "idle");
        assert!(!f.save_after_test && !f.saving, "nothing saved");
    }
}
