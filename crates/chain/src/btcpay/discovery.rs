//! `kassiber/btcpay/discovery.py`: the explicit setup inspection of one
//! BTCPay connection. Stores are read in order (Python reads them on a
//! thread pool and keeps the same result order). The receive addresses of
//! the wallet preview stay in `Inspection::previews` for local matching and
//! never enter the public payload.
use super::client::{scrub_api_key, HttpFailure};
use super::fetch::Reads;
use super::normalize::{self, field, text};
use super::payment_methods as methods;
use super::permissions::{
    capability_permissions, permission_label, server_version, KeyGrant, CAPABILITY_PERMISSIONS,
};
use super::url::{from_py, is_loopback_url, is_onion_url};
use kassiber_envelope::{dict, get, s, set, truthy, AppError};
use kassiber_pyjson::{PyStr, Value};

type Result<T> = std::result::Result<T, AppError>;

const PREVIEW_ADDRESS_COUNT: i64 = 5;
const DEFAULT_TOLERATE: [u16; 4] = [401, 403, 404, 405];

/// `store_id → payment_method_id → addresses`, in discovery order.
pub type Previews = Vec<(String, Vec<(String, Vec<String>)>)>;

pub struct Inspection {
    pub public: Value,
    pub previews: Previews,
    pub grant: KeyGrant,
}

fn warning(code: &str, message: String, extra: Vec<(&str, Value)>) -> Value {
    let mut fields = vec![("code", s(code))];
    fields.extend(extra);
    fields.push(("message", s(message)));
    dict(fields)
}

fn major_version(version: &Option<String>) -> Option<i64> {
    let text = version.as_deref().unwrap_or("");
    let head = text.split('.').next().unwrap_or("");
    kassiber_pytext::parse_int(head)
        .ok()
        .and_then(|n| i64::try_from(n).ok())
}

fn store_entry(raw: &Value) -> Result<Value> {
    let id = normalize::either(&[field(raw, "id"), field(raw, "storeId")]);
    if !truthy(id) {
        return Err(AppError::new(
            "protocol_error",
            "BTCPay store record is missing 'id'",
        ));
    }
    let id = text(id);
    let name = normalize::either(&[field(raw, "name"), field(raw, "label")]);
    let name = if truthy(name) { text(name) } else { id.clone() };
    let archived = match get(raw, "archived") {
        Some(v) => truthy(v),
        None => false,
    };
    Ok(dict([
        ("id", Value::Str(id)),
        ("name", Value::Str(name)),
        ("default_currency", field(raw, "defaultCurrency").clone()),
        ("archived", Value::Bool(archived)),
    ]))
}

fn fetch_preview(
    reads: Reads<'_>,
    store_id: &str,
    method: &Value,
    major: Option<i64>,
) -> Result<(Vec<String>, Option<HttpFailure>)> {
    let store = super::client::quote(store_id);
    let id = from_py(&text(field(method, "payment_method_id")));
    let mut paths = vec![format!(
        "/api/v1/stores/{store}/payment-methods/{}/wallet/preview",
        super::client::quote(&id)
    )];
    if major.is_some_and(|m| m < 2) {
        let currency = from_py(&text(field(method, "currency")));
        paths.push(format!(
            "/api/v1/stores/{store}/payment-methods/onchain/{}/preview",
            super::client::quote(&currency)
        ));
    }
    let mut last = None;
    for path in paths {
        let (payload, error) = reads.optional(
            &path,
            &[
                ("offset", "0".into()),
                ("count", PREVIEW_ADDRESS_COUNT.to_string()),
            ],
            &DEFAULT_TOLERATE,
        )?;
        match error {
            None => {
                let mut addresses = Vec::new();
                if let Value::List(rows) = field(&payload, "addresses") {
                    for row in rows {
                        let address = field(row, "address");
                        if matches!(row, Value::Dict(_)) && truthy(address) {
                            addresses.push(from_py(&text(address)));
                        }
                    }
                }
                return Ok((addresses, None));
            }
            Some(error) => {
                let status = error.status;
                last = Some(error);
                if status != 404 {
                    break;
                }
            }
        }
    }
    Ok((Vec::new(), last))
}

fn error_label(error: &HttpFailure) -> Value {
    if error.status == 403 {
        s("missing_permission")
    } else {
        s(format!("http_{}", error.status))
    }
}

struct StoreResult {
    store: Value,
    methods: Vec<Value>,
    previews: Vec<(String, Vec<String>)>,
    warnings: Vec<Value>,
}

fn inspect_store(
    reads: Reads<'_>,
    entry: Value,
    grant: &KeyGrant,
    major: Option<i64>,
    version: Option<(i64, i64)>,
    bark_supported: bool,
) -> Result<StoreResult> {
    let store_id = from_py(&text(field(&entry, "id")));
    let mut capabilities = if grant.known {
        grant.capabilities(Some(&store_id), version)
    } else {
        dict(
            CAPABILITY_PERMISSIONS
                .iter()
                .map(|(c, _)| (*c, Value::Null)),
        )
    };
    let mut missing: Vec<&str> = capability_permissions(version)[0]
        .iter()
        .filter(|(c, _)| *c != "wallet_history" && field(&capabilities, c) == &Value::Bool(false))
        .map(|(_, p)| *p)
        .collect();
    missing.sort();
    missing.dedup();
    let mut store = entry.clone();
    set(&mut store, "capabilities", capabilities.clone());
    set(
        &mut store,
        "missing_permissions",
        Value::List(missing.into_iter().map(s).collect()),
    );
    set(&mut store, "payment_methods_error", Value::Null);
    let mut result = StoreResult {
        store,
        methods: Vec::new(),
        previews: Vec::new(),
        warnings: Vec::new(),
    };
    if field(&capabilities, "store_catalog") == &Value::Bool(false) {
        set(
            &mut result.store,
            "payment_methods_error",
            s("missing_permission"),
        );
        result.warnings.push(warning(
            "store_catalog_unavailable",
            format!(
                "The key cannot list payment methods for {}. Add '{}' so Kassiber can tell which wallets this store uses.",
                from_py(&text(field(&entry, "name"))),
                permission_label(super::permissions::VIEW_STORE_SETTINGS)
            ),
            vec![("store_id", Value::Str(text(field(&entry, "id"))))],
        ));
        return Ok(result);
    }
    let (raw_methods, error) = reads.optional(
        &format!(
            "/api/v1/stores/{}/payment-methods",
            super::client::quote(&store_id)
        ),
        &[("onlyEnabled", "true".into())],
        &DEFAULT_TOLERATE,
    )?;
    if let Some(error) = error {
        set(
            &mut result.store,
            "payment_methods_error",
            error_label(&error),
        );
        if error.status == 403 && !grant.known {
            set(&mut capabilities, "store_catalog", Value::Bool(false));
            set(&mut capabilities, "wallet_preview", Value::Bool(false));
            set(&mut result.store, "capabilities", capabilities);
        }
        return Ok(result);
    }
    let store_py = PyStr::from(store_id.as_str());
    for raw in normalize::payment_method_rows(&raw_methods) {
        let Some(mut method) = normalize::normalize_payment_method(&store_py, &raw) else {
            continue;
        };
        let history = if truthy(field(&method, "sync_supported")) {
            field(&capabilities, "wallet_history").clone()
        } else {
            Value::Bool(false)
        };
        set(&mut method, "wallet_history_available", history);
        set(&mut method, "wallet_fingerprint", Value::Null);
        set(&mut method, "network", Value::Null);
        set(&mut method, "preview_error", Value::Null);
        if field(&method, "payment_method_id") == &s(methods::BARK_PAYMENT_METHOD_ID) {
            set(&mut method, "wallet_history_error", Value::Null);
            if !truthy(field(&method, "enabled")) {
                set(&mut method, "wallet_history_available", Value::Bool(false));
            } else if field(&method, "wallet_history_available") != &Value::Bool(false) {
                // `_bark_wallet_served`: plugin 0.10 and later serve wallet history.
                let (available, error) =
                    match super::fetch::bark_wallet_history_status(reads, &store_id)? {
                        None => (Value::Bool(true), Value::Null),
                        Some("unavailable") => (Value::Null, s("unavailable")),
                        Some(reason) => (Value::Bool(false), s(reason)),
                    };
                set(&mut method, "wallet_history_available", available);
                set(&mut method, "wallet_history_error", error);
            }
        }
        if field(&method, "payment_method_id") == &s(methods::CASHU_PAYMENT_METHOD_ID)
            && truthy(field(&method, "enabled"))
        {
            // The mode decides whether the store's Lightning books the money too.
            let mode = match super::fetch::cashu_mode(reads, &store_id) {
                Err(error) if error.retryable => super::fetch::CashuMode::Unknown,
                mode => mode?,
            };
            set(&mut method, "cashu_mode", s(mode.as_str()));
        }
        let previewable = field(&method, "rail") == &s(methods::RAIL_ONCHAIN)
            && truthy(field(&method, "bitcoin_asset"))
            && truthy(field(&method, "enabled"));
        if previewable && field(&capabilities, "wallet_preview") == &Value::Bool(false) {
            // The key cannot read the preview on this server (BTCPay 2.4 needs
            // `canviewwallet`); say so instead of asking.
            set(&mut method, "preview_error", s("missing_permission"));
        } else if previewable {
            let (addresses, preview_error) = fetch_preview(reads, &store_id, &method, major)?;
            if !addresses.is_empty() {
                let id = from_py(&text(field(&method, "payment_method_id")));
                set(
                    &mut method,
                    "wallet_fingerprint",
                    normalize::wallet_fingerprint(&addresses).map_or(Value::Null, s),
                );
                let (chain, network) = normalize::network_from_address(&addresses[0]);
                if chain.map(s).unwrap_or(Value::Null) == *field(&method, "chain") {
                    set(&mut method, "network", network.map_or(Value::Null, s));
                }
                if let Some(slot) = result.previews.iter_mut().find(|(k, _)| *k == id) {
                    slot.1 = addresses;
                } else {
                    result.previews.push((id, addresses));
                }
            } else if let Some(error) = preview_error {
                set(&mut method, "preview_error", error_label(&error));
            }
        }
        result.methods.push(method);
    }
    if bark_supported && field(&capabilities, "wallet_history") != &Value::Bool(false) {
        match unlisted_bark_wallet(reads, &store_py, &result.methods) {
            Ok(Some(method)) => result.methods.push(method),
            Ok(None) => {}
            Err(error) if error.code == "protocol_error" => {
                result.warnings.push(warning(
                    "bark_wallet_probe_failed",
                    format!("BTCPay returned an unreadable Bark wallet response for store '{store_id}'. Wallet history availability could not be determined."),
                    vec![("store_id", s(store_id.as_str()))],
                ));
            }
            Err(error) => return Err(error),
        }
    }
    bark_network(&mut result.methods);
    Ok(result)
}

/// Ark checkout can be off while Bark still settles a store's Lightning
/// payments. Check the wallet endpoint during the explicit inspection.
fn unlisted_bark_wallet(
    reads: Reads<'_>,
    store_id: &PyStr,
    listed: &[Value],
) -> Result<Option<Value>> {
    let bark = s(methods::BARK_PAYMENT_METHOD_ID);
    let lightning = [s(methods::RAIL_LIGHTNING), s(methods::RAIL_LNURL)];
    if listed
        .iter()
        .any(|method| field(method, "payment_method_id") == &bark)
        || !listed.iter().any(|method| {
            truthy(field(method, "enabled")) && lightning.contains(field(method, "rail"))
        })
    {
        return Ok(None);
    }
    let (available, error) =
        match super::fetch::bark_wallet_history_status(reads, &from_py(store_id))? {
            None => (Value::Bool(true), Value::Null),
            Some("unavailable") => (Value::Null, s("unavailable")),
            Some(_) => return Ok(None),
        };
    let raw = dict([("paymentMethodId", bark), ("enabled", Value::Bool(false))]);
    Ok(
        normalize::normalize_payment_method(store_id, &raw).map(|mut method| {
            for (key, value) in [
                ("wallet_history_available", available),
                ("wallet_fingerprint", Value::Null),
                ("network", Value::Null),
                ("preview_error", Value::Null),
                ("wallet_history_error", error),
            ] {
                set(&mut method, key, value);
            }
            method
        }),
    )
}

/// No Bark field names the network, so a store's `BTC-ARK` method takes the
/// one its own on-chain Bitcoin methods' addresses prove: exactly one network
/// among them, and not `test` (a `tb1` prefix testnet3, testnet4 and signet
/// share). Anything else leaves it unknown (`None`), as before; the Bark sync
/// still checks the store's Ark addresses against the book's network.
pub(super) fn bark_network(methods_list: &mut [Value]) {
    let mut peers: Vec<Value> = Vec::new();
    for method in methods_list.iter() {
        let network = field(method, "network");
        if field(method, "chain") == &s("bitcoin")
            && field(method, "payment_method_id") != &s(methods::BARK_PAYMENT_METHOD_ID)
            && truthy(network)
            && !peers.contains(network)
        {
            peers.push(network.clone());
        }
    }
    let [network] = peers.as_slice() else {
        return;
    };
    if network == &s("test") {
        return;
    }
    for method in methods_list.iter_mut() {
        if field(method, "payment_method_id") == &s(methods::BARK_PAYMENT_METHOD_ID)
            && !truthy(field(method, "network"))
        {
            set(method, "network", network.clone());
        }
    }
}

/// `inspect_btcpay_connection(client)`.
pub fn inspect(reads: Reads<'_>) -> Result<Inspection> {
    let mut warnings = Vec::new();
    let base = reads.client.base_url().to_owned();
    let (info, _) = reads.optional("/api/v1/server/info", &[], &[403, 404, 405])?;
    let tor = is_onion_url(&base);
    let loopback = is_loopback_url(&base);
    let https = base.starts_with("https://");
    let mut version = None;
    let mut fully_synced = Value::Null;
    let mut supported = Vec::new();
    if matches!(info, Value::Dict(_)) {
        let raw = field(&info, "version");
        version = (truthy(raw))
            .then(|| from_py(&text(raw)))
            .filter(|v| !v.is_empty());
        fully_synced = field(&info, "fullySynched").clone();
        if let Value::List(items) = normalize::either(&[
            field(&info, "supportedPaymentMethods"),
            &Value::List(Vec::new()),
        ]) {
            for item in items.iter().filter(|v| truthy(v)) {
                supported.push(s(methods::canonical(&from_py(&text(item)))));
            }
        }
        if fully_synced == Value::Bool(false) {
            warnings.push(warning(
                "server_not_synced",
                "BTCPay Server is still syncing its node; recent payments may be missing.".into(),
                vec![],
            ));
        }
    }
    let major = major_version(&version);
    let bark_supported = supported.contains(&s(methods::BARK_PAYMENT_METHOD_ID));
    let server = dict([
        ("version", version.clone().map_or(Value::Null, s)),
        (
            "major_version",
            major.map_or(Value::Null, |m| Value::Int(m.into())),
        ),
        ("fully_synced", fully_synced),
        ("supported_payment_methods", Value::List(supported)),
        ("tor", Value::Bool(tor)),
        ("loopback", Value::Bool(loopback)),
        ("transport", s(if https { "https" } else { "http" })),
    ]);
    if !https && !tor && !loopback {
        warnings.push(warning(
            "unencrypted_transport",
            "This connection uses http://. The API key and store data travel unencrypted; use https:// or an onion address.".into(),
            vec![],
        ));
    }
    let (key_payload, key_error) =
        reads.optional("/api/v1/api-keys/current", &[], &[403, 404, 405])?;
    let scrubbed = if key_error.is_none() {
        scrub_api_key(&key_payload)
    } else {
        None
    };
    let grant = KeyGrant::parse(scrubbed.as_ref().map(|(_, p)| p.as_slice()));
    let mut api_key = vec![(
        "label".to_owned(),
        scrubbed
            .as_ref()
            .map_or(Value::Null, |(label, _)| label.clone()),
    )];
    let wallet_version = server_version(field(&server, "version"));
    if let Value::Dict(pairs) = grant.summary(wallet_version) {
        for (key, value) in pairs {
            if let kassiber_pyjson::Key::Str(key) = key {
                api_key.push((from_py(&key), value));
            }
        }
    }
    let api_key = dict(api_key);
    match field(&api_key, "risk").clone() {
        r if r == s("server_admin") => warnings.push(warning("key_server_admin", "This key has server-wide admin rights. Kassiber only reads store data; create a narrower key and revoke this one.".into(), vec![])),
        r if r == s("can_modify_store") => warnings.push(warning("key_can_modify_store", "This key can modify the store, including the wallet customers pay into. Kassiber only needs that for BTCPay's own wallet history.".into(), vec![])),
        r if r == s("can_write") => warnings.push(warning("key_can_write", "This key can create or change data (for example invoices or payouts). Kassiber only reads; a read-only key is safer.".into(), vec![])),
        _ => {}
    }
    let (raw_stores, stores_error) = reads.optional("/api/v1/stores", &[], &[403, 404])?;
    let mut stores = Vec::new();
    match (&stores_error, &raw_stores) {
        (None, Value::List(items)) => {
            for raw in items.iter().filter(|v| matches!(v, Value::Dict(_))) {
                let entry = store_entry(raw)?;
                if truthy(field(&entry, "archived")) {
                    continue;
                }
                stores.push(entry);
            }
        }
        (Some(error), _) if error.status == 404 => {
            return Err(AppError::new(
                "not_found",
                "This URL does not look like a BTCPay Server (the store list returned HTTP 404)",
            )
            .with_hint(
                "Check the server URL; enter the address you open BTCPay with, without /api/v1.",
            ));
        }
        _ => {}
    }
    if stores.is_empty() && grant.known && !grant.stores.is_empty() {
        for id in grant.stores.keys() {
            stores.push(dict([
                ("id", s(id.as_str())),
                ("name", s(id.as_str())),
                ("default_currency", Value::Null),
                ("archived", Value::Bool(false)),
            ]));
        }
    }
    if stores.is_empty() {
        warnings.push(warning(
            "no_store_access",
            "The key cannot see any store. Grant it 'View your stores' for the stores Kassiber should read.".into(),
            vec![],
        ));
    }
    let mut public_stores = Vec::new();
    let mut payment_methods = Vec::new();
    let mut previews = Vec::new();
    for entry in stores {
        let id = from_py(&text(field(&entry, "id")));
        let result = inspect_store(reads, entry, &grant, major, wallet_version, bark_supported)?;
        public_stores.push(result.store);
        payment_methods.extend(result.methods);
        if !result.previews.is_empty() {
            if let Some(slot) = previews
                .iter_mut()
                .find(|(k, _): &&mut (String, Vec<(String, Vec<String>)>)| *k == id)
            {
                slot.1 = result.previews;
            } else {
                previews.push((id, result.previews));
            }
        }
        warnings.extend(result.warnings);
    }
    let mut groups: Vec<(String, Vec<Value>)> = Vec::new();
    for method in &payment_methods {
        let fingerprint = field(method, "wallet_fingerprint");
        if !truthy(fingerprint) {
            continue;
        }
        let key = from_py(&text(fingerprint));
        let member = dict([
            ("store_id", field(method, "store_id").clone()),
            (
                "payment_method_id",
                field(method, "payment_method_id").clone(),
            ),
        ]);
        match groups.iter_mut().find(|(k, _)| *k == key) {
            Some(slot) => slot.1.push(member),
            None => groups.push((key, vec![member])),
        }
    }
    groups.sort_by(|a, b| a.0.cmp(&b.0));
    let shared: Vec<(String, Vec<Value>)> =
        groups.into_iter().filter(|(_, m)| m.len() > 1).collect();
    for (fingerprint, members) in &shared {
        let mut names: Vec<String> = members
            .iter()
            .map(|member| {
                let id = field(member, "store_id");
                public_stores
                    .iter()
                    .rev()
                    .find(|store| field(store, "id") == id)
                    .map(|store| from_py(&text(field(store, "name"))))
                    .unwrap_or_else(|| from_py(&text(id)))
            })
            .collect();
        names.sort();
        names.dedup();
        warnings.push(warning(
            "shared_store_wallet",
            format!(
                "{} pay into the same wallet. Kassiber imports that wallet once and keeps each store's invoices as provenance.",
                names.join(", ")
            ),
            vec![("wallet_fingerprint", s(fingerprint.as_str()))],
        ));
    }
    let shared_wallets = Value::List(
        shared
            .into_iter()
            .map(|(fingerprint, members)| {
                dict([
                    ("wallet_fingerprint", s(fingerprint)),
                    ("members", Value::List(members)),
                ])
            })
            .collect(),
    );
    Ok(Inspection {
        public: dict([
            ("server", server),
            ("api_key", api_key),
            ("stores", Value::List(public_stores)),
            ("payment_methods", Value::List(payment_methods)),
            ("shared_wallets", shared_wallets),
            ("warnings", Value::List(warnings)),
        ]),
        previews,
        grant,
    })
}
#[cfg(test)]
mod tests {
    use super::*;
    use kassiber_net::{test_support::HandledProvider, Consent, Gate, Ledger, Offline};
    use std::sync::{Arc, Mutex};
    use std::time::{Duration, Instant};

    const LIGHTNING: &str = r#"[{"paymentMethodId":"BTC-LN","enabled":true}]"#;

    /// Inspects a fixture server, with a consent bound to another request
    /// unless `right_consent`. Returns the payment methods and the paths asked.
    fn inspect_fixture(
        supported: &'static str,
        stores: &'static [(&'static str, &'static str, u16)],
        right_consent: bool,
    ) -> (Option<Inspection>, Vec<String>) {
        let hits = Arc::new(Mutex::new(Vec::new()));
        let recorded = hits.clone();
        let server = HandledProvider::start(move |request| {
            assert_eq!(request.method, "GET");
            let target = request.target.clone();
            recorded.lock().unwrap().push(target.clone());
            let store = |suffix: &str| {
                stores
                    .iter()
                    .find(|(id, _, _)| target == format!("/api/v1/stores/{id}/{suffix}"))
            };
            let (status, body) = if target == "/api/v1/server/info" {
                (
                    200,
                    format!(r#"{{"version":"2.4.7","supportedPaymentMethods":{supported}}}"#),
                )
            } else if target == "/api/v1/api-keys/current" {
                (404, "{}".into())
            } else if target == "/api/v1/stores" {
                let ids: Vec<String> = stores
                    .iter()
                    .map(|(id, _, _)| format!(r#"{{"id":"{id}"}}"#))
                    .collect();
                (200, format!("[{}]", ids.join(",")))
            } else if let Some((_, methods, _)) = store("payment-methods?onlyEnabled=true") {
                (200, (*methods).to_owned())
            } else if let Some((id, _, wallet)) = store("payment-methods/BTC-ARK/wallet") {
                let body = if *id == "malformed" {
                    "<html>invalid response</html>"
                } else {
                    r#"{"balance":"0.01"}"#
                };
                (*wallet, body.to_owned())
            } else {
                (400, "{}".into())
            };
            (status, body)
        })
        .unwrap();
        let client = |binding| {
            super::super::client::Greenfield::from_backend(
                &serde_json::json!({"url": server.base(), "token": "fixture-key"}),
                Gate::new(|| Offline::Online, Ledger::default()),
                "test",
                binding,
                None,
            )
            .unwrap()
        };
        let asked = client([1; 32]);
        let consenting = if right_consent {
            client([1; 32])
        } else {
            client([2; 32])
        };
        let consent = Consent::explicit_trigger(consenting.request());
        let result = inspect(Reads {
            client: &asked,
            consent: &consent,
            deadline: Instant::now() + Duration::from_secs(30),
            progress: None,
        });
        if right_consent {
            if let Err(error) = &result {
                panic!("{error:?}");
            }
        }
        let hits = hits.lock().unwrap().clone();
        (result.ok(), hits)
    }

    fn bark_methods(inspection: &Inspection) -> Vec<(String, Value, Value, Value)> {
        let Value::List(methods) = field(&inspection.public, "payment_methods") else {
            panic!("missing payment methods");
        };
        methods
            .iter()
            .filter(|method| field(method, "payment_method_id") == &s("BTC-ARK"))
            .map(|method| {
                (
                    from_py(&text(field(method, "store_id"))),
                    field(method, "enabled").clone(),
                    field(method, "wallet_history_available").clone(),
                    field(method, "wallet_history_error").clone(),
                )
            })
            .collect()
    }

    #[test]
    fn a_malformed_bark_probe_warns_without_losing_other_stores() {
        let stores: &[(&str, &str, u16)] =
            &[("malformed", LIGHTNING, 200), ("bark", LIGHTNING, 200)];
        let (inspection, _) = inspect_fixture(r#"["BTC-LN","BTC-ARK"]"#, stores, true);
        let inspection = inspection.unwrap();
        assert_eq!(
            bark_methods(&inspection),
            vec![(
                "bark".into(),
                Value::Bool(false),
                Value::Bool(true),
                Value::Null
            )]
        );
        let Value::List(warnings) = field(&inspection.public, "warnings") else {
            panic!("missing inspection warnings");
        };
        assert!(warnings.iter().any(|warning| {
            field(warning, "code") == &s("bark_wallet_probe_failed")
                && field(warning, "store_id") == &s("malformed")
        }));
        let Value::List(methods) = field(&inspection.public, "payment_methods") else {
            panic!("missing payment methods");
        };
        assert!(methods.iter().any(|method| {
            field(method, "store_id") == &s("malformed")
                && field(method, "payment_method_id") == &s("BTC-LN")
        }));
    }

    #[test]
    fn a_lightning_store_with_ark_checkout_off_offers_its_bark_wallet() {
        let stores: &[(&str, &str, u16)] = &[
            ("bark", LIGHTNING, 200),
            ("down", LIGHTNING, 503),
            ("none", LIGHTNING, 404),
            ("denied", LIGHTNING, 403),
            ("quiet", "[]", 200),
        ];
        let supported = r#"["BTC-CHAIN","BTC-LN","BTC-ARK"]"#;
        // A consent bound to another request asks nothing.
        let (methods, hits) = inspect_fixture(supported, stores, false);
        assert!(methods.is_none());
        assert!(hits.is_empty(), "{hits:?}");

        let (methods, hits) = inspect_fixture(supported, stores, true);
        assert_eq!(
            bark_methods(&methods.unwrap()),
            vec![
                (
                    "bark".into(),
                    Value::Bool(false),
                    Value::Bool(true),
                    Value::Null
                ),
                (
                    "down".into(),
                    Value::Bool(false),
                    Value::Null,
                    s("unavailable")
                ),
            ]
        );
        // A store without Lightning is never asked.
        assert!(!hits
            .iter()
            .any(|hit| hit.starts_with("/api/v1/stores/quiet/payment-methods/BTC-ARK")));
        for store in ["bark", "none", "denied"] {
            let path = format!("/api/v1/stores/{store}/payment-methods/BTC-ARK/wallet");
            assert_eq!(
                hits.iter().filter(|hit| **hit == path).count(),
                1,
                "{hits:?}"
            );
        }
    }

    #[test]
    fn a_listed_bark_method_or_a_server_without_bark_asks_nothing_extra() {
        let listed: &[(&str, &str, u16)] = &[(
            "bark",
            r#"[{"paymentMethodId":"BTC-LN","enabled":true},{"paymentMethodId":"BTC-ARK","enabled":true}]"#,
            200,
        )];
        let (methods, hits) = inspect_fixture(r#"["BTC-LN","BTC-ARK"]"#, listed, true);
        assert_eq!(
            bark_methods(&methods.unwrap()),
            vec![(
                "bark".into(),
                Value::Bool(true),
                Value::Bool(true),
                Value::Null
            )]
        );
        let wallet = "/api/v1/stores/bark/payment-methods/BTC-ARK/wallet";
        assert_eq!(hits.iter().filter(|hit| *hit == wallet).count(), 1);

        let lightning: &[(&str, &str, u16)] = &[("bark", LIGHTNING, 200)];
        let (methods, hits) = inspect_fixture(r#"["BTC-CHAIN","BTC-LN"]"#, lightning, true);
        assert!(bark_methods(&methods.unwrap()).is_empty());
        assert!(!hits.iter().any(|hit| hit.contains("BTC-ARK")), "{hits:?}");
    }
}
