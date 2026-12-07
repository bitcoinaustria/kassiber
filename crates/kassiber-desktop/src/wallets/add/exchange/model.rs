//! exchangeApiModel.ts: exchanges read through a read-only API key, their key guides, the
//! credentials a test or save sends, and what each daemon error code means.

use serde_json::{Map, Value, json};

/// `EXCHANGE_KINDS`.
pub const KINDS: [&str; 9] = [
    "kraken",
    "coinbase",
    "binance",
    "bitpanda",
    "bitvavo",
    "bitstamp",
    "bitfinex",
    "bitcoinde",
    "coinos",
];

pub fn is_kind(kind: &str) -> bool {
    KINDS.contains(&kind.trim().to_lowercase().as_str())
}

/// `exchangeApiKind`: the exchange a wallet syncs from through its API, or `None`. Only a wallet
/// with a backend attached is an API connection: a wallet of the same kind that imports a CSV
/// export (Bitvavo, Bitfinex, the Binance supplemental CSV) keeps its file refresh.
pub fn api_kind(kind: &str, backend_name: Option<&str>) -> Option<String> {
    let kind = kind.trim().to_lowercase();
    (is_kind(&kind) && backend_name.is_some_and(|b| !b.trim().is_empty())).then_some(kind)
}

/// Bitpanda authenticates with the key alone and Coinos with its read-only token; the others
/// sign with a secret.
pub fn needs_secret(kind: &str) -> bool {
    !matches!(kind, "bitpanda" | "coinos")
}

pub fn provider_name(kind: &str) -> &'static str {
    match kind {
        "kraken" => "Kraken",
        "coinbase" => "Coinbase",
        "binance" => "Binance",
        "bitpanda" => "Bitpanda",
        "bitvavo" => "Bitvavo",
        "bitstamp" => "Bitstamp",
        "bitfinex" => "Bitfinex",
        "bitcoinde" => "Bitcoin.de",
        "coinos" => "Coinos",
        _ => "Exchange",
    }
}

/// `ExchangeKeyGuide`.
pub struct KeyGuide {
    pub key_page_url: &'static str,
    /// Provider permission names, shown verbatim; an entry starting with
    /// `connections:` is a locale key for an explanatory label instead.
    pub grant: &'static [&'static str],
    pub deny: &'static [&'static str],
}

/// `EXCHANGE_KEY_GUIDES`. What each sync reads decides the scopes (docs/reference/rust-exchange-sync.md
/// and the exchanges' own pages: bitpanda.md, bitvavo.md, bitstamp.md, bitfinex.md, bitcoinde.md).
pub fn key_guide(kind: &str) -> KeyGuide {
    match kind {
        "coinbase" => KeyGuide {
            key_page_url: "https://www.coinbase.com/settings/api",
            grant: &["wallet:accounts:read", "wallet:transactions:read"],
            deny: &[
                "wallet:transactions:send",
                "wallet:buys:create",
                "wallet:sells:create",
                "wallet:withdrawals:create",
            ],
        },
        "binance" => KeyGuide {
            key_page_url: "https://www.binance.com/en/my/settings/api-management",
            grant: &["Enable Reading"],
            deny: &[
                "Enable Spot & Margin Trading",
                "Enable Withdrawals",
                "Enable Futures",
                "Permits Universal Transfer",
            ],
        },
        "bitpanda" => KeyGuide {
            key_page_url: "https://app.bitpanda.com/my-account/apikey",
            grant: &["Transaction", "Trade (Read)"],
            deny: &["Trade (Write)", "Earn (Write)", "Balances"],
        },
        "bitvavo" => KeyGuide {
            key_page_url: "https://account.bitvavo.com/user/api",
            grant: &["View access"],
            deny: &[
                "Trade digital assets",
                "Withdraw digital assets",
                "Internal Transfer",
                "Administrative",
            ],
        },
        // Bitstamp has no read that reveals write scope; the guide is the only safeguard, so
        // every non-read section is named.
        "bitstamp" => KeyGuide {
            key_page_url: "https://www.bitstamp.net/settings/access-control/api/",
            grant: &["Account balance", "User transactions"],
            deny: &["Orders", "Withdrawals", "Deposits", "Transfers"],
        },
        "bitfinex" => KeyGuide {
            key_page_url: "https://setting.bitfinex.com/api",
            grant: &[
                "Account History: Get historical balances entries and trade information",
                "Wallets: Get wallet balances and addresses",
            ],
            deny: &[
                "Orders: Create and cancel orders",
                "Margin Trading: Claim a position",
                "Margin Funding: Offer, cancel and close funding",
                "Wallets: Transfer between your wallets",
                "Withdraw: Create a new withdrawal",
                "Settings: Write account settings",
            ],
        },
        "bitcoinde" => KeyGuide {
            key_page_url: "https://www.bitcoin.de/de/userprofile/tapi",
            grant: &["showPermissions", "showAccountLedger", "showMyTrades"],
            deny: &[
                "createOrder",
                "executeTrade",
                "createWithdrawal",
                "requestDepositAddress",
            ],
        },
        // Coinos has no key scopes: its read-only token reads payments only, and Kassiber
        // refuses the main token, which can spend.
        "coinos" => KeyGuide {
            key_page_url: "https://coinos.io/docs",
            grant: &["connections:exchange.guide.coinos_grant"],
            deny: &["connections:exchange.guide.coinos_deny"],
        },
        _ => KeyGuide {
            key_page_url: "https://pro.kraken.com/app/settings/api",
            // "Query funds" reads the deposit and withdrawal status that
            // gives a BTC movement its on-chain txid or Lightning rail.
            grant: &[
                "Query closed orders & trades",
                "Query ledger entries",
                "Query funds",
            ],
            deny: &[
                "Deposit funds",
                "Withdraw funds",
                "Create & modify orders",
                "Cancel & close orders",
            ],
        },
    }
}

/// `SECRET_LABEL_KEYS` (Bitpanda reuses Coinbase's label but never shows a secret field;
/// Bitvavo's secret is Coinbase's "API secret" too).
/// A standing note on an exchange's sync card: what its API never returns.
pub fn card_note(kind: &str) -> Option<&'static str> {
    match kind {
        "binance" => Some("connections:exchange.sync.binanceSpotTrades"),
        _ => None,
    }
}

pub fn secret_label_key(kind: &str) -> &'static str {
    match kind {
        "kraken" => "connections:exchange.field.secret.kraken",
        "binance" => "connections:exchange.field.secret.binance",
        "bitstamp" => "connections:exchange.field.secret.bitstamp",
        "bitfinex" => "connections:exchange.field.secret.bitfinex",
        "bitcoinde" => "connections:exchange.field.secret.bitcoinde",
        _ => "connections:exchange.field.secret.coinbase",
    }
}

/// The pasted credentials, exactly as a check or a save sends them.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct Credentials {
    pub exchange: String,
    pub api_key: String,
    pub api_secret: String,
}

pub fn credential_args(c: &Credentials) -> Map<String, Value> {
    let mut m = Map::new();
    m.insert("exchange".into(), json!(c.exchange));
    m.insert("api_key".into(), json!(c.api_key.trim()));
    if needs_secret(&c.exchange) {
        m.insert("api_secret".into(), json!(c.api_secret.trim()));
    }
    m
}

/// True when two drafts would send the same credentials.
pub fn same_credentials(a: &Credentials, b: Option<&Credentials>) -> bool {
    b.is_some_and(|b| credential_args(a) == credential_args(b))
}

/// "api_key" | "api_secret".
pub fn credential_issue(c: &Credentials) -> Option<&'static str> {
    if c.api_key.trim().is_empty() {
        return Some("api_key");
    }
    if needs_secret(&c.exchange) && c.api_secret.trim().is_empty() {
        return Some("api_secret");
    }
    None
}

/// `ExchangeErrorInfo`: the error object a failed daemon request carries.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct ErrorInfo {
    pub code: Option<String>,
    pub message: Option<String>,
    pub hint: Option<String>,
    pub details: Option<Value>,
}

impl ErrorInfo {
    /// `exchangeErrorInfo`: from a reply's `error_detail` (and its message).
    pub fn from_reply(detail: &Value, message: Option<&str>) -> ErrorInfo {
        let s = |k: &str| detail.get(k).and_then(Value::as_str).map(str::to_owned);
        ErrorInfo {
            code: s("code"),
            message: s("message").or_else(|| message.map(str::to_owned)),
            hint: s("hint").filter(|h| !h.is_empty()),
            details: detail.get("details").filter(|d| d.is_object()).cloned(),
        }
    }
}

/// `formatMsatAsBtc`: msat as BTC text, eight decimals, or eleven when not whole sats. Exact:
/// integer arithmetic, never a float.
pub fn format_msat_as_btc(msat: i64) -> String {
    let sign = if msat < 0 { "-" } else { "" };
    let abs = msat.unsigned_abs();
    let whole = abs / 100_000_000_000;
    let frac = abs % 100_000_000_000;
    if frac.is_multiple_of(1000) {
        format!("{sign}{whole}.{:08}", frac / 1000)
    } else {
        format!("{sign}{whole}.{frac:011}")
    }
}

/// `exchangeErrorKind`: the `exchange.error.<kind>` explanation for a daemon error code.
pub fn error_kind(code: Option<&str>) -> &'static str {
    match code.unwrap_or("") {
        "auth_error" => "auth",
        "rate_limited" => "rateLimited",
        "network_egress_disabled" => "offline",
        "interaction_required" => "consent",
        "protocol_error" => "protocol",
        "validation" => "refused",
        "config_error" => "config",
        "plain_http_refused" => "plainHttp",
        "backend_timeout" => "timeout",
        "network_error" | "network_proxy_required" | "network_proxy_unsupported" => "network",
        "app_error" => "http",
        "conflict" => "conflict",
        "wallet_kind_mismatch" => "walletKind",
        // A daemon without these kinds: an older build.
        "daemon_unavailable" | "unsupported_kind" | "kind_not_allowed" | "not_implemented" => {
            "needsRust"
        }
        _ => "unknown",
    }
}

/// Permissions a refused Binance key still holds, when the daemon named them.
pub fn refused_permissions(info: &ErrorInfo) -> Vec<String> {
    info.details
        .as_ref()
        .and_then(|d| d.get("permissions"))
        .and_then(Value::as_array)
        .map(|a| {
            a.iter()
                .filter_map(|x| x.as_str().map(str::to_owned))
                .collect()
        })
        .unwrap_or_default()
}

#[cfg(test)]
mod tests {

    /// Only Binance's card carries a standing note: its API lists no spot
    /// trades, which only the Transaction History export has.
    #[test]
    fn only_binance_notes_what_its_api_never_returns() {
        assert_eq!(
            card_note("binance"),
            Some("connections:exchange.sync.binanceSpotTrades")
        );
        for kind in KINDS.iter().filter(|kind| **kind != "binance") {
            assert_eq!(card_note(kind), None, "{kind}");
        }
    }

    use super::*;

    fn creds(ex: &str, k: &str, s: &str) -> Credentials {
        Credentials {
            exchange: ex.into(),
            api_key: k.into(),
            api_secret: s.into(),
        }
    }

    #[test]
    fn kinds_and_secrets() {
        assert!(
            is_kind("kraken") && is_kind(" Coinbase ") && is_kind("binance") && is_kind("bitpanda")
        );
        assert!(
            is_kind("bitvavo")
                && is_kind("Bitstamp")
                && is_kind("bitfinex")
                && is_kind("bitcoinde")
        );
        assert!(!is_kind("bitcoin.de") && !is_kind("river") && !is_kind(""));
        assert!(needs_secret("kraken") && needs_secret("bitvavo") && !needs_secret("bitpanda"));
        assert!(is_kind("coinos") && !needs_secret("coinos"));
        assert_eq!(provider_name("coinos"), "Coinos");
        assert_eq!(key_guide("coinos").key_page_url, "https://coinos.io/docs");
        // Coinos's labels are prose, so they resolve through both locale bundles.
        for item in key_guide("coinos")
            .grant
            .iter()
            .chain(key_guide("coinos").deny)
        {
            let key = item.strip_prefix("connections:").expect("a locale key");
            for lang in ["en", "de"] {
                let path = format!(
                    "{}/../../assets/i18n/locales/{lang}/connections.json",
                    env!("CARGO_MANIFEST_DIR")
                );
                let bundle: serde_json::Value =
                    serde_json::from_str(&std::fs::read_to_string(path).unwrap()).unwrap();
                let pointer = format!("/{}", key.replace('.', "/"));
                assert!(
                    bundle.pointer(&pointer).and_then(|v| v.as_str()).is_some(),
                    "{lang}: {key}"
                );
            }
        }
        assert_eq!(provider_name("binance"), "Binance");
        assert_eq!(provider_name("bitcoinde"), "Bitcoin.de");
    }

    #[test]
    fn only_a_wallet_with_a_backend_is_an_api_connection() {
        assert_eq!(
            api_kind(" Bitvavo ", Some("bitvavo-api")),
            Some("bitvavo".into())
        );
        // A CSV-imported wallet of an exchange kind keeps its file refresh.
        assert_eq!(api_kind("bitvavo", None), None);
        assert_eq!(api_kind("bitfinex", Some("  ")), None);
        assert_eq!(api_kind("river", Some("river-api")), None);
    }

    #[test]
    fn new_exchanges_have_guides_and_secret_labels() {
        assert_eq!(key_guide("bitvavo").grant, &["View access"]);
        assert!(key_guide("bitstamp").deny.contains(&"Withdrawals"));
        assert_eq!(key_guide("bitfinex").deny.len(), 6);
        assert_eq!(
            key_guide("bitcoinde").key_page_url,
            "https://www.bitcoin.de/de/userprofile/tapi"
        );
        assert_eq!(
            secret_label_key("bitvavo"),
            "connections:exchange.field.secret.coinbase"
        );
        assert_eq!(
            secret_label_key("bitfinex"),
            "connections:exchange.field.secret.bitfinex"
        );
        for k in KINDS {
            let g = key_guide(k);
            assert!(!g.grant.is_empty() && !g.deny.is_empty(), "{k}");
        }
    }

    #[test]
    fn msat_reads_as_exact_btc() {
        assert_eq!(format_msat_as_btc(150_000_000_000), "1.50000000");
        assert_eq!(format_msat_as_btc(1_000), "0.00000001");
        assert_eq!(format_msat_as_btc(1), "0.00000000001");
        assert_eq!(format_msat_as_btc(-2_500_000_000), "-0.02500000");
    }

    #[test]
    fn guides_name_exact_scopes() {
        let k = key_guide("kraken");
        assert_eq!(
            k.grant,
            &[
                "Query closed orders & trades",
                "Query ledger entries",
                "Query funds"
            ]
        );
        assert!(k.deny.contains(&"Withdraw funds"));
        assert_eq!(
            key_guide("bitpanda").key_page_url,
            "https://app.bitpanda.com/my-account/apikey"
        );
    }

    #[test]
    fn sends_exactly_the_trimmed_credentials() {
        let args = credential_args(&creds("kraken", " key ", " secret "));
        assert_eq!(
            Value::Object(args),
            json!({"exchange": "kraken", "api_key": "key", "api_secret": "secret"})
        );
        let bp = credential_args(&creds("bitpanda", "key", "ignored"));
        assert_eq!(
            Value::Object(bp),
            json!({"exchange": "bitpanda", "api_key": "key"})
        );
    }

    #[test]
    fn issues_and_sameness() {
        assert_eq!(credential_issue(&creds("kraken", "", "")), Some("api_key"));
        assert_eq!(
            credential_issue(&creds("kraken", "k", " ")),
            Some("api_secret")
        );
        assert_eq!(credential_issue(&creds("bitpanda", "k", "")), None);
        assert!(same_credentials(
            &creds("kraken", "k ", "s"),
            Some(&creds("kraken", "k", " s"))
        ));
        assert!(!same_credentials(
            &creds("kraken", "k", "s"),
            Some(&creds("kraken", "k", "t"))
        ));
        assert!(same_credentials(
            &creds("bitpanda", "k", "a"),
            Some(&creds("bitpanda", "k", "b"))
        ));
        assert!(!same_credentials(&creds("kraken", "k", "s"), None));
    }

    #[test]
    fn error_codes_and_permissions() {
        assert_eq!(error_kind(Some("auth_error")), "auth");
        assert_eq!(error_kind(Some("network_egress_disabled")), "offline");
        assert_eq!(error_kind(Some("unsupported_kind")), "needsRust");
        assert_eq!(error_kind(Some("plain_http_refused")), "plainHttp");
        assert_eq!(error_kind(Some("network_proxy_required")), "network");
        assert_eq!(error_kind(Some("wallet_kind_mismatch")), "walletKind");
        assert_eq!(error_kind(None), "unknown");
        let info = ErrorInfo::from_reply(
            &json!({"code": "validation", "message": "refused", "hint": "", "details": {"permissions": ["enableWithdrawals", 3]}}),
            None,
        );
        assert_eq!(info.hint, None);
        assert_eq!(
            refused_permissions(&info),
            vec!["enableWithdrawals".to_owned()]
        );
        assert!(refused_permissions(&ErrorInfo::default()).is_empty());
    }
}
