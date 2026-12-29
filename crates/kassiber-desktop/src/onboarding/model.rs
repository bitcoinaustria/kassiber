//! Setup's data and rules, without a screen: the form (`types.ts` / `constants.ts`
//! `DEFAULT_FORM`), the step gates (`gates.ts`), the field hints, the network reach of a choice
//! (`networkReach.ts`), the identity the app keeps (`store/ui.ts` `Identity`), and the step
//! summaries (`index.tsx` `stepSummary`).

use rune::TextEdit;
use serde_json::{Value, json};

use crate::i18n::{Lang, t, tr};
use crate::reports::books::model as reg;
use crate::settings::aiform::{self as af, AiForm};

// ---- constants.ts -------------------------------------------------------------------------------

pub const AUSTRIA_PAIR: &str = "bitcoin-austria";
pub const DEFAULT_ELECTRUM_SSL_PORT: &str = "50002";
pub const DEFAULT_ELECTRUM_TCP_PORT: &str = "50001";
pub const MIN_DATABASE_PASSPHRASE_CHARS: usize = 12;
pub const DEFAULT_TOR_PROXY_HOST: &str = "127.0.0.1";
pub const DEFAULT_TOR_PROXY_PORT: &str = "9050";
pub const FIAT_CURRENCIES: [&str; 4] = ["EUR", "USD", "CHF", "GBP"];

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum DbMode {
    Sqlcipher,
    Plaintext,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum BackendMode {
    Default,
    Custom,
    Skip,
}

impl BackendMode {
    pub fn id(self) -> &'static str {
        match self {
            BackendMode::Default => "default",
            BackendMode::Custom => "custom",
            BackendMode::Skip => "skip",
        }
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum BackendKind {
    Esplora,
    Electrum,
    BitcoinRpc,
}

impl BackendKind {
    pub const ALL: [BackendKind; 3] = [
        BackendKind::Electrum,
        BackendKind::BitcoinRpc,
        BackendKind::Esplora,
    ];
    pub fn id(self) -> &'static str {
        match self {
            BackendKind::Esplora => "esplora",
            BackendKind::Electrum => "electrum",
            BackendKind::BitcoinRpc => "bitcoinrpc",
        }
    }
    pub fn from_id(id: &str) -> Option<BackendKind> {
        BackendKind::ALL.into_iter().find(|k| k.id() == id)
    }
    /// `BACKEND_KIND_LABELS` (English in the web, too).
    pub fn label(self) -> &'static str {
        kind_label(self.id())
    }
}

/// `BACKEND_KIND_LABELS[kind] ?? kind`.
pub fn kind_label(kind: &str) -> &str {
    match kind {
        "esplora" => "Esplora",
        "electrum" => "Electrum / Fulcrum",
        "bitcoinrpc" => "Bitcoin Core RPC",
        "liquid-esplora" => "Liquid Esplora",
        other => other,
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum AiMode {
    Local,
    Remote,
    Disabled,
}

impl AiMode {
    pub fn id(self) -> &'static str {
        match self {
            AiMode::Local => "local",
            AiMode::Remote => "remote",
            AiMode::Disabled => "disabled",
        }
    }
}

/// The provider onboarding saves (`ai.providers.create`, or update of the seeded row).
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct AiChoice {
    pub name: String,
    pub display_name: String,
    pub base_url: String,
    pub kind: String,
    pub acknowledged: bool,
    /// Kept in RAM until setup finishes, then handed to the daemon's keychain store.
    pub api_key: Option<String>,
    /// The wire format a preset fixes (Maple: `chat_completions`); `None` keeps `auto`.
    pub api_format: Option<&'static str>,
}

/// What the data folder setup writes into already holds (its `status`, read when setup starts).
/// Encryption belongs to the folder, not to one books set: a folder that already holds books, or
/// is already encrypted, keeps its storage, and its servers stay as they are.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum Folder {
    /// Not read yet, or the read failed: finishing reads it first.
    #[default]
    Unknown,
    /// A separate database, created only after the user confirms Review.
    NewProject,
    Known {
        books: bool,
        encrypted: bool,
    },
    /// Encrypted and not unlocked: setup asks for the folder's passphrase.
    Locked,
}

impl Folder {
    /// Setup adds a books set beside existing ones.
    pub fn has_books(self) -> bool {
        matches!(self, Folder::Known { books: true, .. } | Folder::Locked)
    }

    /// Setup's storage choice does not apply: the folder's own stays.
    pub fn keeps_storage(self) -> bool {
        matches!(
            self,
            Folder::Known { books: true, .. }
                | Folder::Known {
                    encrypted: true,
                    ..
                }
                | Folder::Locked
        )
    }

    /// Whether the books end up encrypted, given setup's own choice.
    pub fn encrypted(self, choice: DbMode) -> bool {
        match self {
            Folder::Locked
            | Folder::Known {
                encrypted: true, ..
            } => true,
            Folder::Known { books: true, .. } => false,
            _ => choice == DbMode::Sqlcipher,
        }
    }
}

/// `OnboardingForm`; text fields keep their editing state.
#[derive(Clone)]
pub struct Form {
    pub workspace: TextEdit,
    /// The first book inside the set.
    pub profile: TextEdit,
    pub tax_country: String,
    pub fiat: String,
    pub long_term_days: TextEdit,
    pub gains: String,
    pub db_mode: DbMode,
    pub passphrase: TextEdit,
    pub confirm: TextEdit,
    pub enable_touch_id: bool,
    pub recovery_ack: bool,
    pub plaintext_ack: bool,
    pub migrate_credentials: bool,
    pub update_checks: bool,
    pub rpc: super::rpc::Login,
    pub core_ref: Option<(String, String)>,
    /// The data folder `core_ref` was found in, when the user picked one.
    pub core_folder: Option<String>,
    /// A recommendation never selects a server.
    pub backend_mode: Option<BackendMode>,
    pub include_liquid: bool,
    /// An explicit selection of AUSTRIA_PAIR or a setup preset id.
    pub public_server: Option<&'static str>,
    pub backend_kind: BackendKind,
    pub backend_name: TextEdit,
    pub backend_url: TextEdit,
    pub backend_host: TextEdit,
    pub backend_port: TextEdit,
    pub use_ssl: bool,
    pub custom_ca: bool,
    pub certificate: TextEdit,
    pub use_proxy: bool,
    pub proxy_host: TextEdit,
    pub proxy_port: TextEdit,
    /// The assistant step: the shared setup's draft (`crate::assistant::setup`), saved when
    /// setup finishes, and its fourth choice, No AI.
    pub ai: AiForm,
    pub ai_off: bool,
    /// An explicit change to the desktop switch while keeping existing providers.
    pub existing_ai_features: Option<bool>,
    /// The data folder's state; not a field the user edits.
    pub folder: Folder,
    /// The books set names the folder already holds (labels are unique, compared exactly).
    pub taken: Vec<String>,
    /// Whether the folder held books before this Setup created its own: a read after that
    /// finds them, and must not turn this folder into one whose assistant is kept.
    pub books_before: Option<bool>,
}

/// The books set name setup starts with, before the app's language localizes it.
pub const DEFAULT_BOOKS_NAME: &str = "My Books";
const DEFAULT_BOOKS_NAME_KEY: &str = "onboarding:essentials.booksNameDefault";

impl Default for Form {
    /// `DEFAULT_FORM`.
    fn default() -> Form {
        Form {
            workspace: TextEdit::new(DEFAULT_BOOKS_NAME),
            profile: TextEdit::new("Private"),
            tax_country: "at".into(),
            fiat: "EUR".into(),
            long_term_days: TextEdit::new("365"),
            gains: "MOVING_AVERAGE_AT".into(),
            db_mode: DbMode::Sqlcipher,
            passphrase: TextEdit::new(""),
            confirm: TextEdit::new(""),
            enable_touch_id: false,
            recovery_ack: false,
            plaintext_ack: false,
            // Migrating CLI credentials rewrites backends.env and retains a plaintext copy.
            migrate_credentials: false,
            // On by default (owner, 2026-12-07): the setup step shows it, and nothing is saved
            // or contacted until the user finishes setup with it still on.
            update_checks: true,
            backend_mode: None,
            rpc: Default::default(),
            core_ref: None,
            core_folder: None,
            include_liquid: false,
            public_server: None,
            backend_kind: BackendKind::Electrum,
            backend_name: TextEdit::new("home-node"),
            backend_url: TextEdit::new(""),
            backend_host: TextEdit::new(""),
            backend_port: TextEdit::new(DEFAULT_ELECTRUM_SSL_PORT),
            use_ssl: true,
            custom_ca: false,
            certificate: TextEdit::new(""),
            use_proxy: false,
            proxy_host: TextEdit::new(""),
            proxy_port: TextEdit::new(""),
            ai: AiForm {
                kind: "local".into(),
                api_format: "auto",
                ..AiForm::default()
            },
            ai_off: false,
            existing_ai_features: None,
            folder: Folder::Unknown,
            taken: Vec::new(),
            books_before: None,
        }
    }
}

/// Replaces a field's text, keeping the field's focus.
pub fn set_text(e: &mut TextEdit, s: &str) {
    let focused = e.focused;
    *e = TextEdit::new(s);
    e.focused = focused;
}

// ---- Tax country registry bits the web reads in setup ------------------------------------------

/// `requiredFiatCurrency`: the currency a country fixes (generic chooses its own).
pub fn required_fiat(country: &str) -> Option<&'static str> {
    reg::country(country).and_then(|c| c.fiat)
}

/// `usesLongTermDays`: only countries with profile-configured day counts take the day field.
pub fn uses_long_term_days(country: &str) -> bool {
    reg::country(country).is_some_and(|c| c.long_term == reg::LongTerm::Days)
}

/// The registry's ISO code for the legacy `Identity.country` field.
pub fn iso(country: &str) -> Option<&'static str> {
    reg::country(country).and_then(|c| c.iso)
}

/// `onboardingRegionLabel`.
pub fn region_label(country: &str) -> String {
    match country {
        "at" => t("onboarding:essentials.jurisdictionAustria"),
        "generic" => t("onboarding:essentials.jurisdictionGeneric"),
        _ => reg::region_label(country),
    }
}

/// `t("books.method.<token>")` (setup keys every token, UK share matching too).
pub fn method_label(method: &str) -> String {
    t(&format!("onboarding:books.method.{method}"))
}

// ---- URL shapes (the WHATWG parser's answers the checks rely on) --------------------------------

#[derive(Debug, PartialEq, Eq)]
pub struct Url {
    pub scheme: String,
    pub credentials: bool,
    pub host: String,
    pub port: String,
}

/// `new URL(raw)` reduced to what setup asks of it: the scheme, whether a user name or password
/// is present, the host and the port; None where the parser throws.
pub fn parse_url(raw: &str) -> Option<Url> {
    let raw = raw.trim();
    let colon = raw.find(':')?;
    let scheme = raw[..colon].to_ascii_lowercase();
    let mut chars = scheme.chars();
    if !chars.next().is_some_and(|c| c.is_ascii_alphabetic())
        || !chars.all(|c| c.is_ascii_alphanumeric() || matches!(c, '+' | '-' | '.'))
    {
        return None;
    }
    let special = matches!(
        scheme.as_str(),
        "http" | "https" | "ws" | "wss" | "ftp" | "file"
    );
    let rest = &raw[colon + 1..];
    let after = if let Some(r) = rest.strip_prefix("//") {
        r
    } else if special {
        rest.trim_start_matches(['/', '\\'])
    } else {
        // An opaque path: no host.
        return Some(Url {
            scheme,
            credentials: false,
            host: String::new(),
            port: String::new(),
        });
    };
    let end = after.find(['/', '?', '#']).unwrap_or(after.len());
    let authority = &after[..end];
    let (userinfo, hostport) = match authority.rfind('@') {
        Some(i) => (Some(&authority[..i]), &authority[i + 1..]),
        None => (None, authority),
    };
    let credentials = userinfo.is_some_and(|u| !u.is_empty() && u != ":");
    let (host, port) = if let Some(r) = hostport.strip_prefix('[') {
        let close = r.find(']')?;
        let host = format!("[{}]", &r[..close]);
        let tail = &r[close + 1..];
        let port = match tail.strip_prefix(':') {
            Some(p) => p,
            None if tail.is_empty() => "",
            None => return None,
        };
        (host, port)
    } else {
        match hostport.rfind(':') {
            Some(i) => (hostport[..i].to_owned(), &hostport[i + 1..]),
            None => (hostport.to_owned(), ""),
        }
    };
    if !port.chars().all(|c| c.is_ascii_digit())
        || (!port.is_empty() && port.parse::<u32>().ok()? > 65535)
    {
        return None;
    }
    if host
        .chars()
        .any(|c| c.is_whitespace() || matches!(c, '<' | '>' | '^' | '|' | '%' | '\\'))
    {
        return None;
    }
    if special && host.is_empty() {
        return None;
    }
    let default = matches!(
        (scheme.as_str(), port),
        ("http" | "ws", "80") | ("https" | "wss", "443")
    );
    let port = if default || port.is_empty() {
        String::new()
    } else {
        port.parse::<u32>().ok()?.to_string()
    };
    Some(Url {
        scheme,
        credentials,
        host: host.to_ascii_lowercase(),
        port,
    })
}

fn has_http_url(raw: &str) -> bool {
    parse_url(raw).is_some_and(|u| u.scheme == "http" || u.scheme == "https")
}

fn has_inline_credential(raw: &str) -> bool {
    let candidate = if raw.contains("://") {
        raw.to_owned()
    } else {
        format!("ssl://{raw}")
    };
    parse_url(&candidate).is_some_and(|u| u.credentials)
}

fn has_socket_endpoint(raw: &str) -> bool {
    let candidate = if raw.contains("://") {
        raw.to_owned()
    } else {
        format!("ssl://{raw}")
    };
    parse_url(&candidate).is_some_and(|u| {
        matches!(u.scheme.as_str(), "ssl" | "tcp")
            && !u.credentials
            && valid_socket(&u.host, &u.port)
            && !candidate
                .split_once("://")
                .unwrap()
                .1
                .contains(['/', '?', '#', '@'])
    })
}

fn valid_host(host: &str) -> bool {
    let ipv6 = host.strip_prefix('[').and_then(|h| h.strip_suffix(']'));
    match ipv6 {
        Some(ip) => ip.parse::<std::net::Ipv6Addr>().is_ok(),
        None => host.trim_end_matches('.').split('.').all(|label| {
            !label.is_empty()
                && label
                    .bytes()
                    .all(|c| c.is_ascii_alphanumeric() || c == b'-')
        }),
    }
}

fn valid_socket(host: &str, port: &str) -> bool {
    valid_host(host)
        && port.bytes().all(|b| b.is_ascii_digit())
        && port.parse::<u16>().is_ok_and(|p| p > 0)
}

/// `electrumEndpointUrl`.
pub fn electrum_url(host: &str, port: &str, ssl: bool) -> String {
    let (host, port) = (host.trim(), port.trim());
    if host.is_empty() || port.is_empty() {
        return String::new();
    }
    format!("{}://{host}:{port}", if ssl { "ssl" } else { "tcp" })
}

pub fn endpoint_hint(kind: BackendKind, raw: &str) -> Option<&'static str> {
    let trimmed = raw.trim();
    if trimmed.is_empty() {
        return Some("onboarding:connections.endpointRequired");
    }
    if has_inline_credential(trimmed) {
        return Some("onboarding:connections.noCredentials");
    }
    if kind == BackendKind::Electrum {
        return (!has_socket_endpoint(trimmed)).then_some("onboarding:connections.socketHint");
    }
    // Core gets the address as it is.
    let complete = if kind == BackendKind::BitcoinRpc {
        trimmed.to_owned()
    } else {
        crate::settings::model::with_scheme(trimmed)
    };
    let trimmed = complete.as_str();
    let valid = trimmed
        .split_once("://")
        .is_some_and(|(_, rest)| !rest.starts_with(['/', '\\']))
        && parse_url(trimmed).is_some_and(|u| {
            matches!(u.scheme.as_str(), "http" | "https") && u.port != "0" && valid_host(&u.host)
        });
    (!valid).then_some("onboarding:connections.httpHint")
}

/// `isNativeAiProviderLocator`.
pub fn is_native_locator(raw: &str) -> bool {
    matches!(
        raw.trim().to_lowercase().as_str(),
        "claude-cli://default"
            | "codex-cli://default"
            | "opencode-cli://default"
            | "copilot-cli://default"
    )
}

/// `aiBaseUrlHint`.
pub fn ai_url_hint(raw: &str) -> Option<&'static str> {
    let trimmed = raw.trim();
    if trimmed.is_empty() {
        return Some("Base URL is required.");
    }
    if has_inline_credential(trimmed) {
        return Some("onboarding:connections.noCredentials");
    }
    let complete = crate::settings::model::with_scheme(trimmed);
    (!(has_http_url(&complete) || is_native_locator(trimmed)))
        .then_some("Use an http:// or https:// URL, or a supported native CLI locator.")
}

/// `isLoopbackAiHttpUrl`: the host as written (no shorthand IPv4), localhost, 127/8, ::1 or
/// IPv4-mapped 127/8.
pub fn is_loopback_http(raw: &str) -> bool {
    let s = raw.trim();
    let lower = s.to_ascii_lowercase();
    let rest = if lower.starts_with("http://") {
        &s[7..]
    } else if lower.starts_with("https://") {
        &s[8..]
    } else {
        return false;
    };
    let authority = &rest[..rest.find(['/', '?', '#']).unwrap_or(rest.len())];
    let hostinfo = &authority[authority.rfind('@').map_or(0, |i| i + 1)..];
    let host = if let Some(r) = hostinfo.strip_prefix('[') {
        match r.find(']') {
            Some(end) => &r[..end],
            None => return false,
        }
    } else {
        hostinfo.split(':').next().unwrap_or("")
    }
    .to_ascii_lowercase();
    if host == "localhost" {
        return true;
    }
    let parts: Vec<&str> = host.split('.').collect();
    if parts.len() == 4
        && parts
            .iter()
            .all(|p| !p.is_empty() && p.len() <= 3 && p.chars().all(|c| c.is_ascii_digit()))
    {
        if parts
            .iter()
            .any(|p| (p.len() > 1 && p.starts_with('0')) || p.parse::<u32>().unwrap_or(256) > 255)
        {
            return false;
        }
        return parts[0] == "127";
    }
    if !host.contains(':') {
        return false;
    }
    match host.parse::<std::net::Ipv6Addr>() {
        Ok(ip) => ip.is_loopback() || ip.to_ipv4_mapped().is_some_and(|v4| v4.octets()[0] == 127),
        Err(_) => false,
    }
}

/// `isOnionEndpoint` (backendTrust's `endpointHost` defaults to https for a bare host).
pub fn is_onion(url: &str) -> bool {
    let raw = url.trim();
    if raw.is_empty() {
        return false;
    }
    let candidate = if raw.contains("://") {
        raw.to_owned()
    } else {
        format!("https://{raw}")
    };
    let host = match parse_url(&candidate) {
        Some(u) => u
            .host
            .trim_start_matches('[')
            .trim_end_matches(']')
            .to_owned(),
        None => raw.to_lowercase(),
    };
    host.trim_end_matches('.').ends_with(".onion")
}

/// `normalizeOnionHttpEndpoint`.
pub fn normalize_onion_http(value: &str) -> String {
    let trimmed = value.trim();
    if trimmed.is_empty() || trimmed.contains("://") || !is_onion(trimmed) {
        return value.to_owned();
    }
    format!("http://{trimmed}")
}

// ---- networkReach.ts ----------------------------------------------------------------------------

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Reach {
    Internet,
    Device,
}

impl Reach {
    pub fn id(self) -> &'static str {
        match self {
            Reach::Internet => "internet",
            Reach::Device => "device",
        }
    }
}

/// `endpointHost`: the host and a non-default port of any scheme, or the input.
pub fn endpoint_host(url: &str) -> String {
    let trimmed = url.trim();
    match parse_url(trimmed) {
        Some(u) if !u.host.is_empty() => {
            if u.port.is_empty() {
                u.host
            } else {
                format!("{}:{}", u.host, u.port)
            }
        }
        _ => trimmed.to_owned(),
    }
}

/// `endpointReach`.
pub fn endpoint_reach(url: &str) -> Reach {
    let trimmed = url.trim();
    let as_http = match trimmed.find("://") {
        Some(i)
            if trimmed[..i]
                .chars()
                .next()
                .is_some_and(|c| c.is_ascii_alphabetic())
                && trimmed[..i]
                    .chars()
                    .all(|c| c.is_ascii_alphanumeric() || matches!(c, '+' | '-' | '.')) =>
        {
            format!("http://{}", &trimmed[i + 3..])
        }
        _ => format!("http://{trimmed}"),
    };
    if is_loopback_http(&as_http) {
        Reach::Device
    } else {
        Reach::Internet
    }
}

/// `NetworkSummary`.
#[derive(Clone, Debug)]
pub struct Network {
    pub reach: Reach,
    pub label: String,
    /// (host, label)
    pub hosts: Vec<(String, Option<String>)>,
    pub pending: Option<String>,
}

// ---- constants.ts validation ------------------------------------------------------------------

/// `parseTaxLongTermDays`.
pub fn parse_long_term_days(raw: &str) -> Option<u32> {
    let s = raw.trim();
    if s.is_empty() || s.starts_with('0') || !s.chars().all(|c| c.is_ascii_digit()) {
        return None;
    }
    s.parse::<u64>()
        .ok()
        .filter(|d| *d <= 9_007_199_254_740_991)
        .map(|d| d.min(u32::MAX as u64) as u32)
}

/// `taxLongTermDaysHint` (English in the web).
pub fn long_term_days_hint(raw: &str) -> Option<&'static str> {
    let s = raw.trim();
    if s.is_empty() {
        return Some("Required.");
    }
    if parse_long_term_days(s).is_some() {
        return None;
    }
    let int = s.strip_prefix('-').unwrap_or(s);
    if !int.is_empty()
        && int.chars().all(|c| c.is_ascii_digit())
        && s.parse::<i64>().is_ok_and(|n| n < 1)
    {
        return Some("Must be at least 1 day.");
    }
    Some("Use a whole number of days.")
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum PassIssue {
    Required,
    TooShort,
    ConfirmRequired,
    Mismatch,
}

impl PassIssue {
    pub fn hint(self) -> String {
        let key = match self {
            PassIssue::Required => "required",
            PassIssue::TooShort => "tooShort",
            PassIssue::ConfirmRequired => "confirmRequired",
            PassIssue::Mismatch => "mismatch",
        };
        tr(
            &format!("onboarding:security.hint.{key}"),
            &[("min", &MIN_DATABASE_PASSPHRASE_CHARS.to_string())],
        )
    }
}

/// `databasePassphraseIssue` (UTF-16 length, as `.length`).
pub fn passphrase_issue(passphrase: &str, confirmation: &str) -> Option<PassIssue> {
    if passphrase.is_empty() {
        return Some(PassIssue::Required);
    }
    if passphrase.encode_utf16().count() < MIN_DATABASE_PASSPHRASE_CHARS {
        return Some(PassIssue::TooShort);
    }
    if confirmation.is_empty() {
        return Some(PassIssue::ConfirmRequired);
    }
    (passphrase != confirmation).then_some(PassIssue::Mismatch)
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Strength {
    Weak,
    Fair,
    Strong,
}

/// `databasePassphraseStrength` (code points, as `[...s].length`).
pub fn passphrase_strength(p: &str) -> Option<Strength> {
    let len = p.chars().count();
    if len < MIN_DATABASE_PASSPHRASE_CHARS {
        return None;
    }
    let classes = [
        p.chars().any(|c| c.is_ascii_lowercase()),
        p.chars().any(|c| c.is_ascii_uppercase()),
        p.chars().any(|c| c.is_ascii_digit()),
        p.chars().any(|c| !c.is_ascii_alphanumeric()),
    ]
    .iter()
    .filter(|x| **x)
    .count();
    Some(if len >= 20 || (len >= 16 && classes >= 3) {
        Strength::Strong
    } else if len >= 14 || classes >= 3 {
        Strength::Fair
    } else {
        Strength::Weak
    })
}

// ---- gates.ts -----------------------------------------------------------------------------------

impl Form {
    /// The custom endpoint as the backend will store it.
    pub fn custom_endpoint(&self) -> String {
        if self.backend_kind == BackendKind::Electrum {
            electrum_url(
                &self.backend_host.text,
                &self.backend_port.text,
                self.use_ssl,
            )
        } else {
            if self.backend_kind == BackendKind::BitcoinRpc {
                crate::core_rpc::endpoint(&self.backend_url.text)
            } else {
                crate::settings::model::with_scheme(&self.backend_url.text)
            }
        }
    }

    /// `effectiveBackendUrl` (the URL the hint checks, untrimmed for non-Electrum).
    pub fn effective_backend_url(&self) -> String {
        if self.backend_kind == BackendKind::Electrum {
            electrum_url(
                &self.backend_host.text,
                &self.backend_port.text,
                self.use_ssl,
            )
        } else {
            self.custom_endpoint()
        }
    }

    pub fn identity_complete(&self) -> bool {
        !self.workspace.text.trim().is_empty()
            && !self.profile.text.trim().is_empty()
            && crate::book_name::supported(self.profile.text.trim())
            && !self.name_taken()
    }

    /// The books set name is already used in this folder.
    pub fn name_taken(&self) -> bool {
        // An empty name is missing, not taken (the field asks for one).
        let name = self.workspace.text.trim();
        !name.is_empty() && self.taken.iter().any(|t| t == name)
    }

    /// The books set name is still a default setup filled in (in any language).
    pub fn name_is_default(&self) -> bool {
        let name = self.workspace.text.trim();
        name == DEFAULT_BOOKS_NAME
            || Lang::ALL
                .iter()
                .any(|l| crate::i18n::t_in(DEFAULT_BOOKS_NAME_KEY, *l) == name)
    }

    /// The default name in the app's language, when the user has not named the books.
    pub fn localize_default_name(&mut self, lang: Lang) {
        if self.name_is_default() {
            self.workspace = TextEdit::new(crate::i18n::t_in(DEFAULT_BOOKS_NAME_KEY, lang));
        }
    }

    /// A folder that already holds books gets a books set the user names (as Sparrow's new
    /// wallet does): the default is cleared, and the field is required.
    pub fn ask_for_name(&mut self) {
        if self.name_is_default() {
            self.workspace = TextEdit::new("");
        }
    }

    pub fn accounting_complete(&self) -> bool {
        !uses_long_term_days(&self.tax_country)
            || parse_long_term_days(&self.long_term_days.text).is_some()
    }

    pub fn detected_ref(&self) -> Option<&str> {
        let (url, reference) = self.core_ref.as_ref()?;
        (self.backend_mode == Some(BackendMode::Custom)
            && self.backend_kind == BackendKind::BitcoinRpc
            && !self.use_proxy
            && self.custom_endpoint() == *url)
            .then_some(reference.as_str())
    }

    pub fn proxy_complete(&self) -> bool {
        if self.use_proxy {
            self.backend_proxy().is_some()
        } else {
            !is_onion(&self.effective_backend_url())
        }
    }

    pub fn ca_complete(&self) -> bool {
        self.backend_kind != BackendKind::Electrum
            || !self.use_ssl
            || !self.custom_ca
            || !self.certificate.text.trim().is_empty()
    }

    pub fn connections_complete(&self) -> bool {
        match self.backend_mode {
            None => false,
            Some(BackendMode::Skip) => true,
            Some(BackendMode::Default) => self.folder.has_books() || self.public_server_selected(),
            Some(BackendMode::Custom) => {
                !self.backend_name.text.trim().is_empty()
                    && self.proxy_complete()
                    && self.ca_complete()
                    && (!self.manual_core() || self.rpc.complete(self))
                    && endpoint_hint(self.backend_kind, &self.effective_backend_url()).is_none()
            }
        }
    }

    /// Whether the folder held books before this Setup: its AI providers and default are kept.
    pub fn keeps_assistant(&self) -> bool {
        self.books_before.unwrap_or_else(|| self.folder.has_books())
    }

    pub fn ai_complete(&self) -> bool {
        if self.backend_mode == Some(BackendMode::Skip) || self.ai_off || self.keeps_assistant() {
            return true;
        }
        let f = &self.ai;
        match f.route {
            // Nothing chosen: the assistant is set up later, from its own page.
            None => true,
            // A subscription app; Maple (a preset with a key) is checked as one below.
            Some("app") if f.agent.is_some() || f.preset.is_none() => {
                f.agent.is_none() || f.remote_ack
            }
            Some(route) => {
                let Some(p) = f.preset.and_then(af::preset) else {
                    return true;
                };
                if !af::offered_in(p.id, Some(route)) {
                    return true;
                }
                if ai_url_hint(&f.base_url.text).is_some()
                    || is_native_locator(&f.base_url.text)
                    || f.name.text.trim().is_empty()
                    || (af::key_required(f) && f.api_key.text.trim().is_empty())
                {
                    return false;
                }
                af::effective_kind(f) == "local" || f.remote_ack
            }
        }
    }

    /// The provider the assistant step will save when setup finishes, if one was chosen.
    /// None on a folder that already holds books: its AI providers and default are the
    /// folder's, kept as they are.
    pub fn ai_choice(&self) -> Option<AiChoice> {
        if self.ai_off || self.backend_mode == Some(BackendMode::Skip) || self.keeps_assistant() {
            return None;
        }
        let f = &self.ai;
        match f.route? {
            "app" if f.agent.is_some() || f.preset.is_none() => {
                let name = f.agent?;
                let (_, label, url) = crate::assistant::setup::AGENTS
                    .iter()
                    .find(|(n, _, _)| *n == name)?;
                Some(AiChoice {
                    name: name.to_owned(),
                    display_name: (*label).to_owned(),
                    base_url: (*url).to_owned(),
                    kind: "remote".into(),
                    acknowledged: f.remote_ack,
                    api_key: None,
                    api_format: None,
                })
            }
            route => {
                let p = f.preset.and_then(af::preset)?;
                if !af::offered_in(p.id, Some(route)) {
                    return None;
                }
                let display = f.name.text.trim().to_owned();
                let kind = af::effective_kind(f).to_owned();
                Some(AiChoice {
                    name: display.to_lowercase(),
                    display_name: display,
                    base_url: crate::settings::model::with_scheme(&f.base_url.text),
                    acknowledged: kind != "local" && f.remote_ack,
                    kind,
                    api_key: Some(f.api_key.text.trim().to_owned()).filter(|k| !k.is_empty()),
                    api_format: Some(f.api_format).filter(|fmt| *fmt != "auto"),
                })
            }
        }
    }

    /// `ai_setup_mode`: off, a server on this device (or nothing chosen yet), or off-device.
    pub fn ai_mode(&self) -> AiMode {
        if self.ai_off {
            return AiMode::Disabled;
        }
        match self.ai_choice() {
            Some(c) if c.kind != "local" => AiMode::Remote,
            _ => AiMode::Local,
        }
    }

    pub fn essentials_complete(&self) -> bool {
        self.identity_complete() && self.accounting_complete()
    }

    pub fn security_complete(&self) -> bool {
        match self.folder {
            Folder::Locked => return !self.passphrase.text.is_empty(),
            f if f.keeps_storage() => return true,
            _ => {}
        }
        match self.db_mode {
            DbMode::Plaintext => self.plaintext_ack,
            DbMode::Sqlcipher => {
                self.recovery_ack
                    && passphrase_issue(&self.passphrase.text, &self.confirm.text).is_none()
            }
        }
    }

    pub fn review_complete(&self) -> bool {
        self.essentials_complete()
            && self.connections_complete()
            && self.ai_complete()
            && self.security_complete()
    }

    /// The step at `index`'s gate (`DEFAULT_STEPS[i].isComplete`).
    pub fn step_complete(&self, index: usize) -> bool {
        match index {
            0 => self.essentials_complete(),
            1 => self.connections_complete(),
            2 => self.ai_complete(),
            3 => self.security_complete(),
            _ => self.review_complete(),
        }
    }

    /// The proxy `host:port` a custom backend routes through, when both are set.
    pub fn backend_proxy(&self) -> Option<String> {
        let (h, p) = (self.proxy_host.text.trim(), self.proxy_port.text.trim());
        (self.backend_mode == Some(BackendMode::Custom) && self.use_proxy && valid_socket(h, p))
            .then(|| format!("{h}:{p}"))
    }

    fn public_server_selected(&self) -> bool {
        self.public_server == Some(AUSTRIA_PAIR) || self.chosen_server().is_some()
    }

    /// The public server picked in place of the built-in pair, if any.
    pub fn chosen_server(&self) -> Option<&'static crate::settings::backend::Preset> {
        self.public_server
            .and_then(crate::settings::backend::setup_server)
    }

    /// The servers built-in setup adds, as rows: the daemon's built-in ones, or the chosen
    /// server with the Liquid ones; Liquid opt-ins only when ticked.
    pub fn built_in_rows(&self, defaults: &[super::BackendRow]) -> Vec<super::BackendRow> {
        let chosen = self.chosen_server();
        let mut rows: Vec<super::BackendRow> = chosen
            .map(|p| super::BackendRow {
                name: p.id.into(),
                kind: p.protocol.into(),
                url: p.url.into(),
                chain: "bitcoin".into(),
                liquid_opt_in: false,
            })
            .into_iter()
            .collect();
        rows.extend(
            defaults
                .iter()
                // A chosen server replaces only the pair (the daemon's
                // `BITCOIN_PRESETS`) and a configured backend of its name, which
                // the saved row overrides; other configured backends stay.
                .filter(|b| {
                    chosen.is_none_or(|p| {
                        !["mempool", "fulcrum"].contains(&b.name.as_str()) && b.name != p.id
                    })
                })
                .filter(|b| self.include_liquid || !b.liquid_opt_in)
                .cloned(),
        );
        rows
    }

    /// `ui.onboarding.complete`'s args (`finish`).
    pub fn complete_args(&self, mode: BackendMode, long_term_days: u32, gains: &str) -> Value {
        // "default" without a backend authorizes the bundled pair on an empty
        // folder. Keeping existing servers must not grant that permission, even
        // if the folder becomes empty between review and the transaction.
        let mode = if mode == BackendMode::Default
            && (self.folder.has_books() || !self.public_server_selected())
        {
            BackendMode::Skip
        } else {
            mode
        };
        let mut args = json!({
            "workspace_label": or(self.workspace.text.trim(), DEFAULT_BOOKS_NAME),
            "profile_label": or(self.profile.text.trim(), "Private"),
            "tax_country": self.tax_country,
            "fiat_currency": self.fiat,
            "tax_long_term_days": long_term_days,
            "gains_algorithm": gains,
            "backend_setup_mode": mode.id(),
        });
        if mode == BackendMode::Default {
            args["include_liquid_backends"] = json!(self.include_liquid);
            if let Some(p) = self.chosen_server() {
                args["backend"] = json!({
                    "name": p.id,
                    "kind": p.protocol,
                    "url": p.url,
                    "chain": "bitcoin",
                    "network": p.network,
                });
            }
        }
        if mode == BackendMode::Custom {
            let mut b = json!({
                "name": or(self.backend_name.text.trim(), "custom"),
                "kind": self.backend_kind.id(),
                "url": self.custom_endpoint(),
                "chain": "bitcoin",
                "network": "main",
            });
            if self.backend_kind == BackendKind::Electrum
                && self.use_ssl
                && !self.certificate.text.trim().is_empty()
            {
                b["certificate"] = json!(self.certificate.text.trim());
            }
            if let Some(p) = self.backend_proxy() {
                b["tor_proxy"] = json!(p);
            }
            if let Some(reference) = self.detected_ref() {
                b["credential_ref"] = json!(reference);
                if let Some(folder) = &self.core_folder {
                    b["core_folder"] = json!(folder);
                }
            } else if self.manual_core()
                && self.rpc.complete(self)
                && let (Value::Object(backend), Value::Object(login)) = (&mut b, self.rpc.config())
            {
                backend.extend(login);
            }
            args["backend"] = b;
        }
        args
    }
}

pub fn or<'a>(s: &'a str, fallback: &'a str) -> &'a str {
    if s.is_empty() { fallback } else { s }
}

/// `GAINS_ALGORITHM_DEFAULTS[country]`.
pub fn default_gains(country: &str) -> String {
    reg::default_method(country)
}

/// `gainsAlgorithmsFor`.
pub fn gains_for(country: &str) -> Vec<String> {
    reg::methods_for(country)
}

// ---- Step summaries (`stepSummary`) -------------------------------------------------------------

pub fn step_summary(step: usize, f: &Form) -> Option<String> {
    let offline = f.backend_mode == Some(BackendMode::Skip);
    match step {
        0 => Some(
            [
                or(f.workspace.text.trim(), DEFAULT_BOOKS_NAME).to_owned(),
                region_label(&f.tax_country),
                f.fiat.clone(),
            ]
            .join(" · "),
        ),
        1 => match f.backend_mode? {
            BackendMode::Default if f.folder.has_books() => {
                Some(t("onboarding:stepper.summary.keptBackends"))
            }
            BackendMode::Skip => Some(t("onboarding:stepper.summary.offline")),
            BackendMode::Default => Some(t("onboarding:stepper.summary.publicBackends")),
            BackendMode::Custom if super::node::selected(f) => {
                Some(t("onboarding:stepper.summary.localNode"))
            }
            BackendMode::Custom if f.external_core() => {
                Some(crate::core_rpc::label(&f.backend_name.text, false))
            }
            BackendMode::Custom => Some(match f.backend_name.text.trim() {
                "" => t("onboarding:review.sync.customFallbackName"),
                n => n.to_owned(),
            }),
        },
        2 if f.keeps_assistant() => Some(t(match f.existing_ai_features {
            Some(true) => "onboarding:review.ai.valueEnabled",
            Some(false) => "onboarding:stepper.summary.aiOff",
            None => "onboarding:stepper.summary.keptAssistant",
        })),
        2 => Some(if offline || f.ai_off {
            t("onboarding:stepper.summary.aiOff")
        } else {
            match f.ai_choice() {
                None => t("onboarding:stepper.summary.aiLater"),
                Some(c) => tr(
                    if c.kind == "local" {
                        "onboarding:stepper.summary.aiLocal"
                    } else {
                        "onboarding:stepper.summary.aiRemote"
                    },
                    &[("name", &c.display_name)],
                ),
            }
        }),
        3 => Some(t(if f.folder.encrypted(f.db_mode) {
            "onboarding:stepper.summary.encrypted"
        } else {
            "onboarding:stepper.summary.plaintext"
        })),
        _ => None,
    }
}

// ---- Identity (`store/ui.ts`), without paths ----------------------------------------------------

/// Session-only setup details. Only LaunchBook can cross the preferences boundary.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct Identity {
    /// Public project catalog label, never a workspace or profile fallback.
    pub project_alias: Option<String>,
    pub name: String,
    pub workspace: String,
    pub profile: String,
    pub country: String,
    pub encrypted: bool,
    pub tax_country: Option<String>,
    pub fiat_currency: Option<String>,
    pub tax_long_term_days: Option<u32>,
    pub gains_algorithm: Option<String>,
    pub database_mode: Option<String>,
    pub backend_setup_mode: Option<String>,
    pub ai_setup_mode: Option<String>,
    /// `importedProject`: `db#<hash>` of its data root.
    pub imported: Option<String>,
}

/// The allowlist for resuming a session before the database has been opened.
/// The launch root is explicit so a malformed imported key cannot open the default book.
#[derive(Clone, Debug, PartialEq)]
pub struct LaunchBook {
    encrypted: bool,
    imported: Option<String>,
    custom_backend: bool,
}

impl LaunchBook {
    pub fn to_json(&self) -> Value {
        let target = match self.imported.as_deref() {
            None => "launch",
            Some(key) if crate::persist::model::is_book_key(key) => key,
            Some(_) => return Value::Null,
        };
        json!({
            "target": target,
            "encrypted": self.encrypted,
            "customBackend": self.custom_backend,
        })
    }

    pub fn from_json(v: &Value) -> Option<Self> {
        let imported = match v["target"].as_str()? {
            "launch" => None,
            key if crate::persist::model::is_book_key(key) => Some(key.to_owned()),
            _ => return None,
        };
        Some(Self {
            encrypted: v["encrypted"].as_bool()?,
            imported,
            custom_backend: v["customBackend"] == true,
        })
    }

    pub fn resume(&self) -> Identity {
        Identity {
            encrypted: self.encrypted,
            imported: self.imported.clone(),
            backend_setup_mode: self.custom_backend.then(|| "custom".into()),
            ..Default::default()
        }
    }
}

impl Identity {
    pub fn launch_book(&self) -> LaunchBook {
        LaunchBook {
            encrypted: self.is_encrypted(),
            imported: self.imported.clone(),
            custom_backend: self.backend_setup_mode.as_deref() == Some("custom"),
        }
    }

    /// `encryptedWorkspace`.
    pub fn is_encrypted(&self) -> bool {
        self.encrypted || self.database_mode.as_deref() == Some("sqlcipher")
    }
}

/// First sync belongs to the data root, including explicit demo roots.
pub fn book_identity_key(
    identity: Option<&Identity>,
    root: Option<&std::path::Path>,
) -> Option<String> {
    let i = identity?;
    Some(
        i.imported
            .clone()
            .unwrap_or_else(|| crate::persist::model::book_key(root)),
    )
}

/// `GAINS_ALGORITHMS` (ImportProjectPanel's accepted tokens).
pub const GAINS_ALGORITHMS: [&str; 10] = [
    "FIFO",
    "LIFO",
    "HIFO",
    "LOFO",
    "MOVING_AVERAGE",
    "MOVING_AVERAGE_AT",
    "MOVING_AVERAGE_FIFO_PERIOD",
    "UK_SHARE_MATCHING",
    "JP_TOTAL_AVERAGE",
    "JP_MOVING_AVERAGE",
];

#[cfg(test)]
mod tests {
    use super::*;

    fn form() -> Form {
        Form::default()
    }

    #[test]
    fn only_the_first_book_name_must_be_a_report_token() {
        let mut f = form();
        f.workspace = TextEdit::new("My group, 2026");
        f.profile = TextEdit::new("Home:2026");
        assert!(!f.identity_complete());
        f.profile = TextEdit::new("Zuhause – 2026");
        assert!(f.identity_complete());
    }

    /// A server typed without its scheme is judged by the address it is saved with.
    #[test]
    fn a_shorthand_ai_address_off_this_device_needs_the_acknowledgement() {
        let mut f = form();
        f.ai.route = Some("local");
        f.ai.preset = Some("ollama");
        f.ai.name = TextEdit::new("Ollama");
        f.ai.kind = "local".into();
        f.ai.base_url = TextEdit::new("localhost:11434/v1");
        assert!(f.ai_complete());
        assert_eq!(f.ai_choice().unwrap().kind, "local");
        f.ai.base_url = TextEdit::new("inference.example.com/v1");
        assert!(!f.ai_complete());
        f.ai.remote_ack = true;
        assert!(f.ai_complete());
        let choice = f.ai_choice().unwrap();
        assert_eq!(choice.base_url, "https://inference.example.com/v1");
        assert!(choice.kind == "remote" && choice.acknowledged);
    }

    /// Maple picked under "Through your subscription" (the Maple preset on the app way): the
    /// step waits for its key and the off-device acknowledgement, then saves an acknowledged
    /// `tee` provider with its key and fixed API format.
    #[test]
    fn maple_from_the_subscription_way_is_saved_as_its_preset() {
        let mut f = form();
        f.ai.route = Some("app");
        f.ai.preset = Some("maple");
        f.ai.agent = None;
        f.ai.name = TextEdit::new("Maple");
        f.ai.base_url = TextEdit::new("http://127.0.0.1:8080/v1");
        f.ai.kind = "tee".into();
        f.ai.api_format = "chat_completions";
        assert!(!f.ai_complete(), "the key is required");
        f.ai.api_key = TextEdit::new("maple-key");
        assert!(
            !f.ai_complete(),
            "the off-device acknowledgement is required"
        );
        f.ai.remote_ack = true;
        assert!(f.ai_complete());
        let c = f.ai_choice().expect("Maple is saved");
        assert_eq!(c.name, "maple");
        assert_eq!(c.kind, "tee");
        assert!(c.acknowledged);
        assert_eq!(c.api_key.as_deref(), Some("maple-key"));
        assert_eq!(c.api_format, Some("chat_completions"));
        // A subscription app chosen instead is still the app.
        f.ai.agent = Some("claude");
        f.ai.preset = None;
        assert_eq!(f.ai_choice().map(|c| c.name), Some("claude".into()));
    }

    #[test]
    fn url_checks_follow_the_web() {
        assert_eq!(
            endpoint_hint(BackendKind::Electrum, ""),
            Some("onboarding:connections.endpointRequired")
        );
        assert_eq!(
            endpoint_hint(BackendKind::Electrum, "ssl://host:50002"),
            None
        );
        assert_eq!(endpoint_hint(BackendKind::Electrum, "host:50001"), None);
        assert!(endpoint_hint(BackendKind::Electrum, "ssl://host").is_some());
        assert_eq!(
            endpoint_hint(BackendKind::Electrum, "ssl://u:p@host:1"),
            Some("onboarding:connections.noCredentials")
        );
        assert_eq!(
            endpoint_hint(BackendKind::Esplora, "https://mempool.example/api"),
            None
        );
        assert_eq!(
            endpoint_hint(BackendKind::Esplora, "ssl://x:1"),
            Some("onboarding:connections.httpHint")
        );
        assert_eq!(endpoint_hint(BackendKind::Esplora, "mempool.example"), None);
        assert_eq!(electrum_url(" h ", "1", false), "tcp://h:1");
        assert_eq!(electrum_url("", "1", true), "");
    }

    #[test]
    fn loopback_rules_match_the_daemon() {
        assert!(is_loopback_http("http://localhost:11434/v1"));
        assert!(is_loopback_http("http://127.0.0.1:1"));
        assert!(is_loopback_http("http://[::1]:8080"));
        assert!(is_loopback_http("http://[::ffff:127.0.0.1]/"));
        assert!(!is_loopback_http("http://127.1/"));
        assert!(!is_loopback_http("http://0127.0.0.1/"));
        assert!(!is_loopback_http("http://example.com"));
        assert!(!is_loopback_http("ftp://localhost"));
        assert_eq!(ai_url_hint("claude-cli://default"), None);
        assert_eq!(endpoint_reach("ssl://127.0.0.1:50002"), Reach::Device);
        assert_eq!(
            endpoint_reach("index.bitcoin-austria.at:50002"),
            Reach::Internet
        );
        assert_eq!(
            endpoint_host("ssl://index.bitcoin-austria.at:50002"),
            "index.bitcoin-austria.at:50002"
        );
        assert_eq!(endpoint_host("https://mempool.space/api"), "mempool.space");
        assert!(is_onion("abc.onion:50001"));
        assert_eq!(
            normalize_onion_http("abc.onion/api"),
            "http://abc.onion/api"
        );
    }

    #[test]
    fn passphrase_rules() {
        assert_eq!(passphrase_issue("", ""), Some(PassIssue::Required));
        assert_eq!(passphrase_issue("short", ""), Some(PassIssue::TooShort));
        assert_eq!(
            passphrase_issue("twelve chars", ""),
            Some(PassIssue::ConfirmRequired)
        );
        assert_eq!(
            passphrase_issue("twelve chars", "twelve charz"),
            Some(PassIssue::Mismatch)
        );
        assert_eq!(passphrase_issue("twelve chars", "twelve chars"), None);
        assert_eq!(passphrase_strength("aaaaaaaaaaa"), None);
        assert_eq!(passphrase_strength("aaaaaaaaaaaa"), Some(Strength::Weak));
        assert_eq!(passphrase_strength("aaaaaaaaaaaaaa"), Some(Strength::Fair));
        assert_eq!(
            passphrase_strength("Aa1aaaaaaaaaaaaa"),
            Some(Strength::Strong)
        );
        assert_eq!(
            passphrase_strength("aaaaaaaaaaaaaaaaaaaa"),
            Some(Strength::Strong)
        );
    }

    #[test]
    fn incomplete_proxy_never_passes_the_sync_or_review_gate() {
        let mut f = form();
        f.backend_mode = Some(BackendMode::Custom);
        f.backend_kind = BackendKind::Electrum;
        set_text(&mut f.backend_name, "node");
        set_text(&mut f.backend_host, "home.onion");
        f.use_proxy = false;
        assert!(!f.connections_complete());
        f.use_proxy = true;
        for (host, port) in [
            ("", "9050"),
            ("localhost", ""),
            ("local", "0"),
            ("local", "65536"),
            ("u:p@local", "1"),
            ("http://local", "1"),
            ("::1", "1"),
        ] {
            set_text(&mut f.proxy_host, host);
            set_text(&mut f.proxy_port, port);
            assert!(!f.connections_complete());
            assert!(!f.review_complete());
        }
        set_text(&mut f.proxy_host, "[::1]");
        set_text(&mut f.proxy_port, "9050");
        assert!(f.connections_complete());
        assert_eq!(
            f.complete_args(BackendMode::Custom, 0, "FIFO")["backend"]["tor_proxy"],
            "[::1]:9050"
        );
        for host in ["host:1", "host/path", "host?query", "https://host"] {
            set_text(&mut f.backend_host, host);
            assert!(!f.connections_complete());
        }
    }

    #[test]
    fn custom_ca_requires_a_path_before_using_tls() {
        let mut f = form();
        f.backend_mode = Some(BackendMode::Custom);
        set_text(&mut f.backend_host, "node.example");
        f.custom_ca = true;
        assert!(!f.connections_complete());
        set_text(&mut f.certificate, "/test/ca.pem");
        assert!(f.connections_complete());
        assert_eq!(
            f.complete_args(BackendMode::Custom, 0, "FIFO")["backend"]["certificate"],
            "/test/ca.pem"
        );
    }

    #[test]
    fn detected_core_credentials_are_bound_to_the_direct_endpoint() {
        let mut f = form();
        f.backend_mode = Some(BackendMode::Custom);
        f.backend_kind = BackendKind::BitcoinRpc;
        let url = "http://127.0.0.1:38329";
        f.backend_url = TextEdit::new(url);
        f.core_ref = Some((url.into(), "opaque".into()));
        let args = |f: &Form| f.complete_args(BackendMode::Custom, 0, "FIFO");
        assert_eq!(args(&f)["backend"]["credential_ref"], "opaque");
        assert!(args(&f)["backend"].get("core_folder").is_none());
        f.core_folder = Some("/drive/Bitcoin".into());
        assert_eq!(args(&f)["backend"]["core_folder"], "/drive/Bitcoin");
        f.use_proxy = true;
        assert!(args(&f)["backend"].get("credential_ref").is_none());
        assert!(args(&f)["backend"].get("core_folder").is_none());
        f.use_proxy = false;
        f.backend_url = TextEdit::new("http://127.0.0.1:8332");
        assert!(args(&f)["backend"].get("credential_ref").is_none());
    }

    #[test]
    fn complete_args_carry_the_choices() {
        let mut f = form();
        f.backend_mode = Some(BackendMode::Custom);
        f.backend_name = TextEdit::new(" home ");
        f.backend_host = TextEdit::new("node.example");
        f.use_proxy = true;
        f.proxy_host = TextEdit::new("127.0.0.1");
        f.proxy_port = TextEdit::new("9050");
        let a = f.complete_args(BackendMode::Custom, 0, "MOVING_AVERAGE_AT");
        assert_eq!(a["backend"]["url"], "ssl://node.example:50002");
        assert_eq!(a["backend"]["name"], "home");
        assert_eq!(a["backend"]["tor_proxy"], "127.0.0.1:9050");
        assert_eq!(a["backend"]["network"], "main");
        assert!(a.get("include_liquid_backends").is_none());
        f.public_server = Some(AUSTRIA_PAIR);
        let d = f.complete_args(BackendMode::Default, 0, "FIFO");
        assert_eq!(d["backend_setup_mode"], "default");
        assert_eq!(d["include_liquid_backends"], false);
        assert!(d.get("backend").is_none());
    }

    /// A public server picked in built-in setup goes with the built-in mode, in place of the
    /// Bitcoin pair; the Liquid opt-in still applies to the rows shown.
    #[test]
    fn a_chosen_public_server_replaces_the_built_in_pair() {
        let row = |name: &str, chain: &str, liquid_opt_in: bool| super::super::BackendRow {
            name: name.into(),
            kind: "electrum".into(),
            url: format!("ssl://{name}.example:50002"),
            chain: chain.into(),
            liquid_opt_in,
        };
        let defaults = [
            row("mempool", "bitcoin", false),
            row("fulcrum", "bitcoin", false),
            row("home", "bitcoin", false),
            row("esplora-mempool-space", "bitcoin", false),
            row("liquid", "liquid", true),
        ];
        let names = |f: &Form| -> Vec<String> {
            f.built_in_rows(&defaults)
                .into_iter()
                .map(|b| b.name)
                .collect()
        };
        let mut f = form();
        f.backend_mode = Some(BackendMode::Default);
        assert!(!f.connections_complete());
        f.public_server = Some(AUSTRIA_PAIR);
        assert!(f.connections_complete());
        assert_eq!(
            names(&f),
            ["mempool", "fulcrum", "home", "esplora-mempool-space"]
        );
        f.public_server = Some("esplora-mempool-space");
        f.include_liquid = true;
        // A configured backend of the dotenv stays, as completion keeps it; one
        // named like the chosen preset gives way to the saved preset row.
        assert_eq!(names(&f), ["esplora-mempool-space", "home", "liquid"]);
        let a = f.complete_args(BackendMode::Default, 0, "FIFO");
        assert_eq!(a["backend_setup_mode"], "default");
        assert_eq!(a["include_liquid_backends"], true);
        assert_eq!(
            a["backend"],
            json!({"name": "esplora-mempool-space", "kind": "esplora",
                "url": "https://mempool.space/api", "chain": "bitcoin", "network": "main"})
        );
        // A preset setup does not offer never reaches the daemon.
        f.public_server = Some("electrum-c3soft");
        assert!(!f.connections_complete());
        let invalid = f.complete_args(BackendMode::Default, 0, "FIFO");
        assert_eq!(invalid["backend_setup_mode"], "skip");
        assert!(invalid.get("backend").is_none());
        // A folder that already holds books keeps its servers: no chosen server is sent.
        f.public_server = Some("esplora-mempool-space");
        f.folder = Folder::Known {
            books: true,
            encrypted: false,
        };
        let kept = f.complete_args(BackendMode::Default, 0, "FIFO");
        assert_eq!(kept["backend_setup_mode"], "skip");
        assert!(kept.get("backend").is_none());
    }

    #[test]
    fn identity_keeps_no_paths() {
        let mut id = Identity {
            project_alias: Some("Catalog name".into()),
            name: "Private".into(),
            workspace: "My Books".into(),
            profile: "Private".into(),
            country: "AT".into(),
            imported: Some(crate::persist::model::book_key(Some(std::path::Path::new(
                "/tmp/x/data",
            )))),
            ..Default::default()
        };
        let v = id.launch_book().to_json();
        for private in ["/tmp", "Private", "My Books", "Catalog name", "AT"] {
            assert!(!v.to_string().contains(private));
        }
        let restored = LaunchBook::from_json(&v).unwrap().resume();
        assert_eq!(restored.imported, id.imported);
        assert!(restored.workspace.is_empty() && restored.profile.is_empty());
        assert_eq!(book_identity_key(Some(&restored), None), id.imported);
        assert!(LaunchBook::from_json(&json!({"target": "/x", "encrypted": true})).is_none());
        for invalid in ["/x", "launch"] {
            id.imported = Some(invalid.into());
            assert!(id.launch_book().to_json().is_null());
        }
    }
}
