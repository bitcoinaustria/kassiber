//! Generic JSON is pass-through input, using CPython's decoder and coercions.
//! Keep the original Python-shaped row until normalization: JSON numbers are
//! Python floats/ints, and raw evidence must retain their Python spelling.
use super::*;
use crate::unicode_binding_error as unicode_error;
use kassiber_envelope::{get, truthy as py_truthy, type_name};
use kassiber_pyjson::{Key, Options};

// Interpretation must never erase a surrogate and accidentally turn an
// invalid identifier/quantity into a valid one. Original evidence keeps the
// code points; text that SQLite would bind is checked separately below.
fn py_str(value: &Py) -> String {
    match value {
        Py::Bytes(bytes) => kassiber_pyjson::bytes_repr(bytes),
        Py::Str(s) => match s.as_str() {
            Some(text) => text.to_owned(),
            None => s
                .code_points()
                .map(|p| char::from_u32(p).unwrap_or(char::REPLACEMENT_CHARACTER))
                .collect(),
        },
        other => kassiber_envelope::py_str(other),
    }
}
pub(super) fn load(file: &str) -> Result<Vec<csv::Row>, AppError> {
    let mut payload = csv::read_json(file, "JSON import", true)?;
    if matches!(payload, Py::Dict(_)) {
        payload = get(&payload, "transactions")
            .cloned()
            .unwrap_or(Py::List(vec![]));
    }
    let Py::List(records) = payload else {
        return Err(AppError::new(
            "app_error",
            "JSON import must be a list of transaction objects",
        ));
    };
    records
        .into_iter()
        .enumerate()
        .map(|(i, record)| {
            let data = projection(&record);
            super::settlement::object(&data, i + 1)?;
            Ok(csv::Row {
                headers: vec![],
                data,
                rest: None,
                original: Some(record),
            })
        })
        .collect()
}

/// A projection for evidence interpretation only. The serialized original is
/// retained independently; non-finite floats never change the evidence bytes.
pub(super) fn projection(value: &Py) -> Json {
    match value {
        Py::Bytes(bytes) => json!(kassiber_pyjson::bytes_repr(bytes)),
        Py::Null => Json::Null,
        Py::Bool(b) => json!(b),
        Py::Str(_) => json!(py_str(value)),
        Py::Int(n) => serde_json::from_str(&n.to_string()).unwrap(),
        Py::Float(n) => {
            serde_json::from_str(&kassiber_pyjson::float_repr(*n)).unwrap_or(Json::Null)
        }
        Py::Decimal(d) => json!(d.to_string()),
        Py::List(items) => Json::Array(items.iter().map(projection).collect()),
        Py::Dict(items) => Json::Object(
            items
                .iter()
                .filter_map(|(k, v)| match k {
                    Key::Str(k) => Some((py_str(&Py::Str(k.clone())), projection(v))),
                    _ => None,
                })
                .collect(),
        ),
    }
}
pub(super) fn dump(value: &Py) -> Result<String, AppError> {
    kassiber_pyjson::dumps(
        value,
        &Options {
            sort_keys: true,
            ..Default::default()
        },
    )
    .map_err(|e| AppError::new("internal_error", e.to_string()))
}
pub(super) fn raw(value: &Py) -> Result<(String, Json), AppError> {
    let raw = match value {
        Py::Str(s) => match s.as_str() {
            Some(text) => text.to_owned(),
            None => s
                .code_points()
                .map(|p| char::from_u32(p).map_or_else(|| format!("\\u{p:04x}"), |c| c.to_string()))
                .collect::<String>(),
        },
        other => dump(other)?,
    };
    let parsed = kassiber_pytext::loads(&raw);
    if !matches!(parsed, Ok(Py::Dict(_))) {
        if let Py::Str(s) = value {
            if s.has_surrogates() {
                return Err(unicode_error(s));
            }
        }
    }
    let Ok(mut parsed) = parsed else {
        return Ok((raw, Json::Null));
    };
    let serialized = if let Py::Dict(items) = &mut parsed {
        // Reserved markers only Kassiber's own readers set: never from
        // the input (`stamp_provenance`; Kraken's reversal, re-applied by
        // its native readers; the Bark sync's Lightning stamp; the coinos v3
        // import's own rows, stamped by `coinosv3::stamp`; an exchange sync's
        // payment hash, stamped by `exchange_api::normalized_rows`).
        items.retain(|(key, _)| {
            !matches!(key, Key::Str(s) if s.as_str() == Some("_kassiber_provenance")
                || s.as_str() == Some(REVERSED_BY)
                || s.as_str() == Some(BARK_SYNC)
                || s.as_str() == Some(kassiber_custody::evidence::COINOSV3_IMPORT_MARK)
                || s.as_str() == Some(kassiber_custody::evidence::SYNC_PAYMENT_HASH_MARK))
        });
        dump(&parsed)?
    } else {
        raw
    };
    Ok((serialized, projection(&parsed)))
}

/// The reserved raw marker of a provider movement the provider booked back,
/// naming the row that reverses it. Only the native Kraken readers set it
/// (`exchange_api::reversed`); every input's own is stripped.
pub(super) const REVERSED_BY: &str = "_kassiber_reversed_by";

/// The reserved raw marker the BTCPay Bark sync alone stamps on a Lightning
/// send or receipt it writes (`stamp_provenance`), so custody's payment-hash
/// provenance (`btcpay::synced::owns_payment_hash`) can tell it from a file
/// import of the same shape; every input's own is stripped. Not
/// `_kassiber_provenance`, whose `import_source` names the canonical event of
/// a row without a txid (`kassiber_custody::evidence`).
pub(crate) const BARK_SYNC: &str = "_kassiber_bark_sync";
/// The `_kassiber_provenance.import_source` of a BTCPay on-chain
/// wallet-history row the sync wrote.
pub(crate) const BTCPAY_SYNC: &str = "btcpay";

/// `normalize_import_record`'s reserved marker: only the native node
/// adapters, whose source labels Kassiber's sync code fixes, stamp
/// `_kassiber_provenance` on a dict `raw_json` (after `raw` stripped any
/// supplied one).
pub(super) fn stamp_provenance(
    label: &str,
    raw_json: String,
    raw: Json,
) -> Result<(String, Json), AppError> {
    let label = kassiber_pytext::lower(kassiber_pytext::strip(label)).replace('_', "-");
    if label.starts_with("btcpay-bark:") {
        // The Bark on-chain principal rows custody can link by their txid:
        // the sends and, since 2026-12-05, the on-chain receives.
        let is_bark_onchain = raw
            .get("source")
            .and_then(Json::as_str)
            .is_some_and(|s| s.trim().eq_ignore_ascii_case("btcpay_bark_wallet"))
            && raw
                .get("part")
                .and_then(Json::as_str)
                .is_some_and(|s| s.trim().eq_ignore_ascii_case("principal"))
            && raw.get("kind").and_then(Json::as_str).is_some_and(|s| {
                matches!(
                    s.trim().to_ascii_lowercase().as_str(),
                    "send-onchain" | "offboard" | "onchain-send" | "onchain-receive"
                )
            });
        if !is_bark_onchain {
            return stamp_bark_lightning(raw_json, raw);
        }
        let Ok(Py::Dict(mut items)) = kassiber_pytext::loads(&raw_json) else {
            return Ok((raw_json, raw));
        };
        items.push((
            Key::from("_kassiber_provenance"),
            kassiber_envelope::dict([("import_source", Py::Str("btcpay-bark".into()))]),
        ));
        let parsed = Py::Dict(items);
        return Ok((dump(&parsed)?, projection(&parsed)));
    }
    // A BTCPay on-chain wallet-history row (`sync::btcpay::sync_wallet`'s
    // `btcpay:<backend>:<store>` label): custody links it only with this
    // row-bound marker (`kassiber_custody` `btcpay_chain`).
    if label.starts_with("btcpay:") {
        if raw.get("TransactionId").is_none() {
            return Ok((raw_json, raw));
        }
        let Ok(Py::Dict(mut items)) = kassiber_pytext::loads(&raw_json) else {
            return Ok((raw_json, raw));
        };
        items.push((
            Key::from("_kassiber_provenance"),
            kassiber_envelope::dict([("import_source", Py::Str(BTCPAY_SYNC.into()))]),
        ));
        let parsed = Py::Dict(items);
        return Ok((dump(&parsed)?, projection(&parsed)));
    }
    if !["lnd", "core-lightning"].contains(&label.as_str()) {
        return Ok((raw_json, raw));
    }
    let Ok(Py::Dict(mut items)) = kassiber_pytext::loads(&raw_json) else {
        return Ok((raw_json, raw));
    };
    items.push((
        Key::from("_kassiber_provenance"),
        kassiber_envelope::dict([("import_source", Py::Str(label.as_str().into()))]),
    ));
    let parsed = Py::Dict(items);
    Ok((dump(&parsed)?, projection(&parsed)))
}

/// A Bark Lightning principal row of the Bark sync takes `BARK_SYNC`.
fn stamp_bark_lightning(raw_json: String, raw: Json) -> Result<(String, Json), AppError> {
    let text = |key: &str| {
        raw.get(key)
            .and_then(Json::as_str)
            .map(|s| s.trim().to_ascii_lowercase())
            .unwrap_or_default()
    };
    if text("source") != crate::btcpay::bark::RAW_SOURCE
        || text("part") != crate::btcpay::bark::PART_PRINCIPAL
        || !matches!(
            text("kind").as_str(),
            "lightning-send" | "lightning-receive"
        )
    {
        return Ok((raw_json, raw));
    }
    let Ok(Py::Dict(mut items)) = kassiber_pytext::loads(&raw_json) else {
        return Ok((raw_json, raw));
    };
    items.push((Key::from(BARK_SYNC), Py::Bool(true)));
    let parsed = Py::Dict(items);
    Ok((dump(&parsed)?, projection(&parsed)))
}

/// The evidence of a passed-through record: its own `raw_json`, or the record
/// itself. [`raw`] of the result gives the same again, so one call serves the
/// whole normalization of a row.
pub(super) fn evidence(record: &Py) -> &Py {
    get(record, "raw_json")
        .filter(|v| **v != Py::Null)
        .unwrap_or(record)
}

pub(super) fn prepare(
    record: &Py,
    evidence_raw: &Result<(String, Json), AppError>,
) -> Result<csv::Row, AppError> {
    let mut data = projection(record);
    let Py::Dict(fields) = record else {
        return Err(AppError::new(
            "internal_error",
            format!("'{}' object has no attribute 'get'", type_name(record)),
        ));
    };
    // Python's dec(), str_or_none(), and timestamps use str(value), never
    // JSON serialization. Keep native types for metadata binding below.
    for (key, value) in fields {
        let Key::Str(key) = key else { continue };
        let Some(key) = key.as_str() else { continue };
        if !matches!(key, "raw_json" | "kind" | "description" | "counterparty") {
            data[key] = if *value == Py::Null {
                Json::Null
            } else {
                json!(py_str(value))
            };
        }
    }
    for key in [
        "direction",
        "txid",
        "id",
        "asset",
        "fiat_currency",
        "external_id_kind",
        "pricing_source_kind",
        "fiat_price_source_kind",
        "pricing_quality",
        "_match_existing_ignore_fee",
    ] {
        if get(record, key).is_some_and(|v| !py_truthy(v)) {
            data[key] = json!("");
        }
    }
    for (key, alias) in [
        ("pricing_provider", "provider"),
        ("pricing_pair", "pair"),
        ("pricing_granularity", "granularity"),
        ("pricing_method", "method"),
        ("pricing_external_ref", "external_ref"),
    ] {
        let value = get(record, key)
            .filter(|v| py_truthy(v))
            .or_else(|| get(record, alias));
        data[key] = value
            .filter(|v| **v != Py::Null)
            .map_or(Json::Null, |v| json!(py_str(v)));
        data.as_object_mut().unwrap().remove(alias);
    }
    // The flag keeps its spelling for `fee_convention::statement`, which accepts only an
    // explicit true or false: a JSON `"false"` or `0.0` must not read as true.
    data["amount_includes_fee"] = json!(match get(record, "amount_includes_fee") {
        None | Some(Py::Null) => String::new(),
        Some(Py::Bool(true)) => "true".into(),
        Some(Py::Bool(false)) => "false".into(),
        Some(value @ (Py::Int(_) | Py::Str(_))) => py_str(value),
        Some(other) => kassiber_envelope::py_repr(other),
    });
    let occurred = ["occurred_at", "timestamp", "date"]
        .into_iter()
        .find_map(|k| get(record, k).filter(|v| py_truthy(v)));
    data["occurred_at"] = occurred.map_or(Json::Null, |v| json!(py_str(v)));
    data.as_object_mut().unwrap().remove("timestamp");
    data.as_object_mut().unwrap().remove("date");
    for key in ["confirmed_at", "pricing_timestamp", "pricing_fetched_at"] {
        if get(record, key).is_some_and(|v| {
            *v != Py::Null && !matches!(v, Py::Str(s) if s.as_str()==Some("")) && !py_truthy(v)
        }) {
            // A present zero/bool timestamp reaches parse_timestamp, which
            // refuses it as missing. Preserve that distinction from absence.
            data[key] = Json::Bool(false);
        }
    }
    // Invalid opaque text is a binding refusal, not a parsing refusal: an
    // unchanged repeat may never write it. The placeholder is never persisted.
    data["raw_json"] = match evidence_raw {
        Ok((text, _)) => json!(text),
        Err(_) => json!(py_str(evidence(record))),
    };
    if let Some(v) = get(record, "swap_refund_funding_vout") {
        data["swap_refund_funding_vout"] = match v {
            Py::Bool(b) => json!(i32::from(*b).to_string()),
            Py::Float(f) if f.is_finite() => json!(format!("{:.0}", f.trunc())),
            _ => data["swap_refund_funding_vout"].clone(),
        };
    }
    Ok(csv::Row {
        headers: vec![],
        data,
        rest: None,
        original: None,
    })
}

pub(super) fn metadata(record: &Py, key: &str) -> Result<Sql, AppError> {
    match get(record, key) {
        None | Some(Py::Null) => Ok(Sql::Null),
        Some(Py::Bool(b)) => Ok(Sql::Integer(i64::from(*b))),
        Some(Py::Int(n)) => n.to_string().parse().map(Sql::Integer).map_err(|_| {
            AppError::new(
                "internal_error",
                "Python int too large to convert to SQLite INTEGER",
            )
        }),
        Some(Py::Float(f)) if f.is_nan() => Ok(Sql::Null),
        Some(Py::Float(f)) => Ok(Sql::Real(*f)),
        Some(Py::Str(s)) if s.has_surrogates() => Err(unicode_error(s)),
        Some(Py::Str(s)) => Ok(Sql::Text(s.as_str().unwrap().into())),
        Some(v) => Err(AppError::new(
            "internal_error",
            format!(
                "Error binding parameter {}: type '{}' is not supported",
                match key {
                    "kind" => 30,
                    "description" => 32,
                    _ => 33,
                },
                type_name(v)
            ),
        )),
    }
}

pub(super) fn text_bindings(
    record: &Py,
    fields: &Fields,
    evidence_error: Option<AppError>,
) -> BTreeMap<String, AppError> {
    let mut errors = BTreeMap::new();
    let primary = |key: &str, alias: &str| {
        get(record, key)
            .filter(|v| py_truthy(v))
            .or_else(|| get(record, alias))
    };
    for (key, value) in [
        ("external_id", primary("txid", "id")),
        ("asset", get(record, "asset")),
        ("fiat_currency", get(record, "fiat_currency")),
        ("pricing_provider", primary("pricing_provider", "provider")),
        ("pricing_pair", primary("pricing_pair", "pair")),
        (
            "pricing_granularity",
            primary("pricing_granularity", "granularity"),
        ),
        ("pricing_method", primary("pricing_method", "method")),
        (
            "pricing_external_ref",
            primary("pricing_external_ref", "external_ref"),
        ),
        (
            "pricing_source_kind",
            primary("pricing_source_kind", "fiat_price_source_kind"),
        ),
        ("pricing_quality", get(record, "pricing_quality")),
        ("payment_hash_source", get(record, "payment_hash_source")),
    ] {
        if fields.get(key).is_some_and(|v| *v != Sql::Null) {
            if let Some(Py::Str(s)) = value {
                if s.has_surrogates() {
                    errors.insert(key.into(), unicode_error(s));
                }
            }
        }
    }
    if let Some(error) = evidence_error {
        errors.insert("raw_json".into(), error);
    }
    errors
}
