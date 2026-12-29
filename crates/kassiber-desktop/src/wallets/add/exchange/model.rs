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
            key_page_url: "https://portal.cdp.coinbase.com/api-keys/secret",
            grant: &["View"],
            deny: &["Trade", "Transfer"],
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
            grant: &["transaction", "trading"],
            deny: &[
                "trading-write",
                "earn-write",
                "card-write",
                "balance",
                "earn",
            ],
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
        "coinbase" => "connections:exchange.field.secret.coinbase",
        "binance" => "connections:exchange.field.secret.binance",
        "bitstamp" => "connections:exchange.field.secret.bitstamp",
        "bitfinex" => "connections:exchange.field.secret.bitfinex",
        "bitcoinde" => "connections:exchange.field.secret.bitcoinde",
        _ => "connections:exchange.field.secret.bitvavo",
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
    let whole = super::super::libs::wallet_material::joined;
    m.insert("api_key".into(), json!(whole(&c.api_key)));
    if needs_secret(&c.exchange) {
        // A PEM key keeps its lines.
        let secret = if c.api_secret.contains("-----") {
            c.api_secret.trim().to_owned()
        } else {
            whole(&c.api_secret)
        };
        m.insert("api_secret".into(), json!(secret));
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
        "upstream_error" => "unavailable",
        "credential_echo" => "credentialEcho",
        "exchange_source_changed" => "sourceChanged",
        "project_operation_in_progress" => "readBusy",
        "import_changed_rows" => "checkAgain",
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

/// Render only typed, local reasons and bounded numeric waits. A provider's
/// arbitrary error list must never become text in the dialog.
pub fn explanation(error: &ErrorInfo) -> (&'static str, Option<usize>) {
    let details = error.details.as_ref().unwrap_or(&Value::Null);
    let kind = error_kind(error.code.as_deref());
    match kind {
        "refused" if details["reason"] == "exchange_export_conflict" => ("fullHistory", None),
        "refused" if details["reason"] == "inactive_exchange_rows" => ("reviewBookings", None),
        "config" if details["reason"] == "coinbase_cdp_key" => ("coinbaseKey", None),
        "config" if details["reason"] == "kraken_secret" => ("krakenSecret", None),
        "auth" if details["reason"] == "bitpanda_write_scope" => ("bitpandaWrite", None),
        "auth" if details["reason"] == "bitpanda_read_scope" => ("bitpandaRead", None),
        "auth"
            if details["reason"] == "invalid_nonce"
                || details["binance_code"] == -1021
                || details["bitfinex_code"] == 10114
                || details["bitcoinde_error_code"] == 4
                || matches!(details["bitvavo_error_code"].as_u64(), Some(302 | 304))
                || matches!(
                    details["bitstamp_code"].as_str(),
                    Some("API0004" | "API0017" | "API0018")
                ) =>
        {
            ("clock", None)
        }
        "auth" if details["bitvavo_error_code"] == 307 || details["bitstamp_code"] == "API0002" => {
            ("ipDenied", None)
        }
        "auth" if matches!(details["bitvavo_error_code"].as_u64(), Some(305 | 306)) => {
            ("inactive", None)
        }
        "auth" if details["permissions"].is_array() || details["write_permissions"].is_array() => {
            ("writeAccess", None)
        }
        "auth" if details["reason"] == "temporary_lockout" => ("locked", None),
        "rateLimited" => match details["retry_after_seconds"].as_u64() {
            Some(wait @ 1..=86400) => ("retryAfter", Some(wait as usize)),
            _ if details["http_status"] == 418 => ("blocked", None),
            _ => (kind, None),
        },
        _ => (kind, None),
    }
}

/// Stored syncs can report a single count or one per category. Only the
/// settlement categories tell us whether the provider completed an entry.
pub fn skipped_counts(skipped: &Value) -> (usize, usize) {
    let count = |v: &Value| v.as_u64().unwrap_or(0) as usize;
    let Some(counts) = skipped.as_object() else {
        return (count(skipped), 0);
    };
    let (mut other, mut unsettled) = (0usize, 0usize);
    for (key, n) in counts {
        if matches!(key.as_str(), "unsettled_orders" | "unsettled_movements") {
            unsettled = unsettled.saturating_add(count(n));
        } else {
            other = other.saturating_add(count(n));
        }
    }
    (other, unsettled)
}

/// Extra permissions the daemon identified on a refused key.
pub fn refused_permissions(info: &ErrorInfo) -> Vec<String> {
    info.details
        .as_ref()
        .and_then(|d| d.get("permissions").or_else(|| d.get("write_permissions")))
        .and_then(Value::as_array)
        .map(|a| {
            a.iter()
                .filter_map(Value::as_str)
                .filter(|s| {
                    !s.is_empty()
                        && s.len() <= 80
                        && s.bytes()
                            .all(|b| b.is_ascii_alphanumeric() || matches!(b, b'_' | b'-' | b':'))
                })
                .take(32)
                .map(str::to_owned)
                .collect()
        })
        .unwrap_or_default()
}

#[cfg(test)]
mod tests {

    use super::*;

    fn creds(ex: &str, k: &str, s: &str) -> Credentials {
        Credentials {
            exchange: ex.into(),
            api_key: k.into(),
            api_secret: s.into(),
        }
    }

    #[test]
    fn uncompleted_orders_and_transfers_are_distinct_from_filtered_rows() {
        assert_eq!(
            skipped_counts(&json!({
                "unsettled_movements":1, "unsettled_orders":2, "internal_moves":4
            })),
            (4, 3)
        );
        assert_eq!(skipped_counts(&json!(5)), (5, 0));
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
    fn msat_reads_as_exact_btc() {
        assert_eq!(format_msat_as_btc(150_000_000_000), "1.50000000");
        assert_eq!(format_msat_as_btc(1_000), "0.00000001");
        assert_eq!(format_msat_as_btc(1), "0.00000000001");
        assert_eq!(format_msat_as_btc(-2_500_000_000), "-0.02500000");
    }

    #[test]
    fn setup_distinguishes_time_limits_and_coinbase_credentials() {
        let explain = |code: &str, details: Value| {
            explanation(&ErrorInfo::from_reply(
                &json!({"code":code, "details":details}),
                None,
            ))
        };
        assert_eq!(
            explain("rate_limited", json!({"retry_after_seconds":17})),
            ("retryAfter", Some(17))
        );
        assert_eq!(
            explain(
                "rate_limited",
                json!({"retry_after_seconds":"17", "kraken_errors":["private"]})
            ),
            ("rateLimited", None)
        );
        assert_eq!(
            explain("rate_limited", json!({"http_status":418})),
            ("blocked", None)
        );
        assert_eq!(
            explain("validation", json!({"reason":"inactive_exchange_rows"})),
            ("reviewBookings", None)
        );
        assert_eq!(
            explain("validation", json!({"reason":"exchange_export_conflict"})),
            ("fullHistory", None)
        );
        assert_eq!(
            explain("config_error", json!({"reason":"coinbase_cdp_key"})),
            ("coinbaseKey", None)
        );
        assert_eq!(
            explain("config_error", json!({"reason":"kraken_secret"})),
            ("krakenSecret", None)
        );
        assert_eq!(
            explain("upstream_error", Value::Null),
            ("unavailable", None)
        );
        assert_eq!(
            explain("credential_echo", Value::Null),
            ("credentialEcho", None)
        );
        assert_eq!(
            explain("exchange_source_changed", Value::Null),
            ("sourceChanged", None)
        );
        assert_eq!(
            explain("project_operation_in_progress", Value::Null),
            ("readBusy", None)
        );
        for details in [
            json!({"reason":"invalid_nonce"}),
            json!({"binance_code":-1021}),
            json!({"bitfinex_code":10114}),
            json!({"bitcoinde_error_code":4}),
            json!({"bitstamp_code":"API0017"}),
            json!({"bitvavo_error_code":304}),
        ] {
            assert_eq!(explain("auth_error", details), ("clock", None));
        }
        let bitfinex = ErrorInfo::from_reply(
            &json!({
                "code":"auth_error", "details":{"write_permissions":["wallets","private text"]}
            }),
            None,
        );
        assert_eq!(explanation(&bitfinex), ("writeAccess", None));
        assert_eq!(refused_permissions(&bitfinex), ["wallets"]);
        assert_eq!(key_guide("coinbase").grant, ["View"]);
        assert_ne!(secret_label_key("coinbase"), secret_label_key("bitvavo"));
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
}
