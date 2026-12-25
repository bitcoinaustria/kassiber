use crate::{
    config,
    descriptors::truthy as json_truthy,
    publication::row::{field, or_text, rows, Result},
};
use kassiber_envelope::{dict, get, s, truthy, AppError};
use kassiber_pyjson::Value;
use kassiber_store::rusqlite::Connection;
use serde_json::Value as Json;

#[derive(Clone, Debug, Default, PartialEq)]
pub struct Options {
    pub wallet: Option<String>,
    pub rates: bool,
    pub journals: bool,
    pub auto_pair: bool,
    pub force_full: bool,
}

pub(crate) fn wallets(
    conn: &Connection,
    profile: &str,
    reference: Option<&str>,
) -> Result<Vec<Value>> {
    if let Some(reference) = reference.filter(|v| !v.is_empty()) {
        let found = rows(
            conn,
            "SELECT * FROM wallets WHERE profile_id=? AND (id=? OR lower(label)=lower(?)) ORDER BY label ASC",
            [profile, reference, reference],
        )?;
        if found.is_empty() {
            return Err(AppError::new(
                "not_found",
                format!("Wallet '{reference}' was not found"),
            ));
        }
        return Ok(found);
    }
    rows(
        conn,
        "SELECT * FROM wallets WHERE profile_id=? ORDER BY label ASC",
        [profile],
    )
}

pub(crate) fn wallet_config(row: &Value) -> Result<Json> {
    let raw = or_text(field(row, "config_json"));
    let parsed: Json = serde_json::from_str(if raw.is_empty() { "{}" } else { &raw })
        .map_err(|_| AppError::new("internal_error", "Invalid wallet configuration JSON"))?;
    if !parsed.is_object() {
        return Err(AppError::new(
            "internal_error",
            "Wallet configuration must be an object",
        ));
    }
    Ok(parsed)
}

/// `core_wallets.stored_wallet_config(wallet)`: a wallet row's stored
/// configuration, refusing one that is not an object. Planning a sync from a
/// guessed configuration could skip or misroute the wallet's sources.
pub(crate) fn stored_wallet_config(row: &Value) -> Result<Json> {
    wallet_config(row).map_err(|_| {
        let label = field(row, "label");
        AppError::new(
            "invalid_wallet_config",
            format!(
                "Wallet '{}' has an unreadable stored configuration",
                kassiber_envelope::py_str(label)
            ),
        )
        .with_hint("Edit or remove this wallet, then sync again.")
        .with_details(dict([("wallet", label.clone())]))
    })
}

fn wallet_payload(wallet: &Value, force: bool) -> Value {
    let mut payload = vec![
        ("wallet_id", field(wallet, "id").clone()),
        ("wallet_label", field(wallet, "label").clone()),
    ];
    if force {
        payload.push(("force_full", Value::Bool(true)));
    }
    dict(payload)
}

fn spec(
    kind: &str,
    class: &str,
    key: String,
    label: String,
    payload: Value,
    priority: i64,
) -> Value {
    dict([
        ("job_type", s(kind)),
        ("source_type", s(class)),
        ("source_key", s(key)),
        ("source_label", s(label)),
        ("payload", payload),
        ("priority", Value::from(priority)),
    ])
}

fn wallet_spec(
    wallet: &Value,
    kind: &str,
    class: &str,
    label: &str,
    priority: i64,
    force: bool,
) -> Value {
    let mut result = spec(
        kind,
        class,
        format!("{class}:{}", or_text(field(wallet, "id"))),
        format!("{} {label}", or_text(field(wallet, "label"))),
        wallet_payload(wallet, force),
        priority,
    );
    kassiber_envelope::set(&mut result, "single_flight", Value::Bool(!force));
    result
}

/// The backend selection of a wallet whose history an on-chain backend sync
/// observes (the `onchain_wallet_history` source [`build`] plans) and that
/// has synced at least once: its configured backend name, or `""` for the
/// book's default. `None` for every other wallet (file imports, BTCPay and
/// Lightning sources, manual and exchange wallets) and for one that never
/// synced, so nothing here grants contact with a backend the wallet does not
/// already use. Reads the stored row only.
pub fn onchain_backend_selection(kind: &str, config_json: &str) -> Option<String> {
    onchain_backend(kind, config_json)
        .filter(|(_, synced)| *synced)
        .map(|(name, _)| name)
}

/// [`onchain_backend_selection`] before the wallet's first sync too, with
/// whether it has synced.
pub fn onchain_backend(kind: &str, config_json: &str) -> Option<(String, bool)> {
    let mut config: Json = serde_json::from_str(if config_json.is_empty() {
        "{}"
    } else {
        config_json
    })
    .ok()?;
    if !config.is_object() || config::normalize_btcpay(&mut config).is_err() {
        return None;
    }
    let file = config.get("source_file").is_some_and(json_truthy)
        && config.get("source_format").is_some_and(json_truthy);
    if kind == "coreln" || file {
        return None;
    }
    let descriptor = config::optional_text(config.get("descriptor")).is_some()
        || (config::optional_text(config.get("xpub")).is_some()
            && config.get("script_types").is_some_and(json_truthy));
    let addresses = config::addresses(config.get("addresses")).ok()?;
    if !descriptor && addresses.is_empty() {
        return None;
    }
    Some((
        config::optional_text(config.get("backend")).unwrap_or_default(),
        config::optional_text(config.get("last_synced_at")).is_some(),
    ))
}

/// Whether BTCPay's history of a store's on-chain wallet is this wallet's
/// source, not its Bark wallet or a payment ledger: its sends state only the
/// net debit, the miner fee inside it. Reads the stored row only.
pub fn btcpay_chain_history(kind: &str, config_json: &str) -> bool {
    kind == "custom"
        && serde_json::from_str::<Json>(config_json)
            .is_ok_and(|mut config| btcpay_onchain(&mut config))
}

/// Whether a stored configuration, which it normalizes, names a BTCPay
/// store's on-chain wallet: not its Bark wallet or a payment ledger.
pub(crate) fn btcpay_onchain(config: &mut Json) -> bool {
    use kassiber_custody::interpretation::btcpay_chain::{BARK_METHODS, LEDGER_MODES};
    let text =
        |config: &Json, key: &str| config::optional_text(config.get(key)).unwrap_or_default();
    config.is_object()
        && config::normalize_btcpay(config).is_ok()
        && text(config, "sync_source") == "btcpay"
        && !LEDGER_MODES.contains(&text(config, "source_mode").to_lowercase().as_str())
        && !BARK_METHODS.contains(
            &text(config, "payment_method_id")
                .to_uppercase()
                .replace('_', "-")
                .as_str(),
        )
}

pub fn build(conn: &Connection, profile: &str, options: &Options) -> Result<Vec<Value>> {
    let mut specs = Vec::new();
    for wallet in wallets(conn, profile, options.wallet.as_deref())? {
        let mut config = stored_wallet_config(&wallet)?;
        if options.wallet.is_none() && !config::in_sync_all(&config, options.force_full)? {
            continue;
        }
        config::normalize_btcpay(&mut config)?;
        if config::optional_text(config.get("sync_source")).is_some() {
            specs.push(wallet_spec(
                &wallet,
                "btcpay_wallet_source",
                "btcpay_wallet",
                "BTCPay wallet source",
                20,
                options.force_full,
            ));
        }
        let file = config.get("source_file").is_some_and(json_truthy)
            && config.get("source_format").is_some_and(json_truthy);
        if field(&wallet, "kind") != &s("coreln") && !file {
            let descriptor = config::optional_text(config.get("descriptor")).is_some()
                || (config::optional_text(config.get("xpub")).is_some()
                    && config.get("script_types").is_some_and(json_truthy));
            if descriptor || !config::addresses(config.get("addresses"))?.is_empty() {
                specs.push(wallet_spec(
                    &wallet,
                    "onchain_wallet_history",
                    "onchain_wallet",
                    "on-chain history",
                    30,
                    options.force_full,
                ));
            }
        }
        if !config::provenance(config.get("btcpay_provenance").unwrap_or(&Json::Null))?
            .as_array()
            .is_none_or(|v| v.is_empty())
        {
            specs.push(wallet_spec(
                &wallet,
                "btcpay_provenance",
                "btcpay_provenance",
                "BTCPay provenance",
                40,
                options.force_full,
            ));
        }
    }
    if options.wallet.is_none() {
        for route in rows(conn, "SELECT * FROM btcpay_account_routes WHERE profile_id=? ORDER BY backend_name ASC,store_id ASC,payment_method_id ASC,action ASC", [profile])? {
            let mut payload = dict([
                ("account_route_id", field(&route, "id").clone()),
                ("backend", field(&route, "backend_name").clone()),
                ("store_id", field(&route, "store_id").clone()),
                ("payment_method_id", field(&route, "payment_method_id").clone()),
            ]);
            if options.force_full {
                kassiber_envelope::set(&mut payload, "force_full", Value::Bool(true));
            }
            let mut result = spec(
                "btcpay_provenance", "btcpay_provenance",
                format!("btcpay_provenance:account:{}", or_text(field(&route, "id"))),
                format!("BTCPay provenance {} {}", or_text(field(&route, "backend_name")), or_text(field(&route, "store_id"))),
                payload, 40,
            );
            kassiber_envelope::set(&mut result, "single_flight", Value::Bool(!options.force_full));
            specs.push(result);
        }
    }
    if options.rates {
        specs.push(spec(
            "market_rate_coverage",
            "market_rates",
            format!("market_rates:{profile}"),
            "Market-rate coverage".into(),
            dict::<&str>([]),
            70,
        ));
    }
    if options.journals {
        let payload = if options.auto_pair {
            dict([("auto_pair", Value::Bool(true))])
        } else {
            dict::<&str>([])
        };
        specs.push(journal(profile, payload));
    }
    Ok(specs)
}

pub(super) fn journal(profile: &str, payload: Value) -> Value {
    spec(
        "journal_refresh",
        "journals",
        format!("journals:{profile}"),
        "Journal refresh".into(),
        payload,
        80,
    )
}

pub fn filter_by_policy(specs: Vec<Value>, policy: &Value, force: bool) -> Vec<Value> {
    specs
        .into_iter()
        .filter(|spec| {
            force
                || get(
                    field(policy, "source_classes"),
                    &or_text(field(spec, "source_type")),
                )
                .is_some_and(truthy)
        })
        .collect()
}

#[cfg(test)]
mod backend_selection_tests {
    use super::onchain_backend_selection as selection;

    #[test]
    fn only_a_synced_onchain_wallet_names_its_backend() {
        let synced = r#""last_synced_at": "2025-06-01T00:00:00Z""#;
        let address = format!(r#"{{"addresses": ["bc1q"], "backend": "home", {synced}}}"#);
        assert_eq!(selection("address", &address).as_deref(), Some("home"));
        let default = format!(r#"{{"descriptor": "wpkh(x)", {synced}}}"#);
        assert_eq!(selection("descriptor", &default).as_deref(), Some(""));
        for (kind, config) in [
            (
                "address",
                r#"{"addresses": ["bc1q"], "backend": "home"}"#.to_owned(),
            ),
            ("address", format!(r#"{{"backend": "home", {synced}}}"#)),
            ("coreln", format!(r#"{{"addresses": ["bc1q"], {synced}}}"#)),
            (
                "address",
                format!(
                    r#"{{"addresses": ["bc1q"], "source_file": "f.csv", "source_format": "csv", {synced}}}"#
                ),
            ),
            ("address", "not json".to_owned()),
            ("address", String::new()),
        ] {
            assert_eq!(selection(kind, &config), None, "{kind} {config}");
        }
    }
}
