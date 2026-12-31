//! The keys of one wallet (docs/reference/chain-observers.md#several-keys-in-one-wallet).
//! A wallet is what the owner calls a wallet: an imported history and the
//! public keys of its accounts belong to one, never to a second or hidden one.
use super::*;
use sha2::{Digest, Sha256};

/// Wallets that can take a key: they are on chain and fill from files or keys.
pub(super) const TAKES_KEYS: [&str; 5] = ["wasabi", "custom", "ledgerlive", "descriptor", "xpub"];
const HISTORIES: &str = "histories";
const KEY_FIELDS: [&str; 6] = [
    "descriptor",
    "change_descriptor",
    "xpub",
    "script_types",
    "descriptor_source",
    "synthesize_change",
];

/// The key in public material (`material::normalize`), without its scope.
fn public_key(material: &Value) -> Value {
    let mut key = json!({});
    for field in KEY_FIELDS {
        if let Some(value) = material.get(field).filter(|v| !v.is_null()) {
            key[field] = value.clone();
        }
    }
    key
}

/// The public key in `text`, for [`super::Operation::AddKey`]. A bare extended
/// public key does not say its address type, so without `script_type` the
/// wallet watches all of them: the unused ones never show a transaction.
pub fn key_material(
    text: &str,
    script_type: Option<&str>,
    network: Option<&str>,
) -> Result<Value, AppError> {
    let mut options = match script_type.filter(|kind| !kind.trim().is_empty()) {
        Some(kind) => json!({ "script_type": kind }),
        None => json!({ "script_types": descriptors::SCRIPT_TYPES }),
    };
    // An export can name its network, which must be the wallet's.
    if let Some(network) = network.filter(|network| !network.is_empty()) {
        options["network"] = json!(network);
    }
    let material = crate::material::normalize(kassiber_pytext::strip(text), &options)
        .map_err(descriptors::Error::into_app)?;
    Ok(public_key(&material))
}

/// The keys in `config`, the wallet's first one before `more_keys`.
pub(super) fn stored(config: &Value) -> Vec<Value> {
    let first = public_key(config);
    let known = ["descriptor", "xpub"]
        .iter()
        .any(|field| first.get(field).is_some_and(descriptors::truthy));
    let more = config["more_keys"]
        .as_array()
        .into_iter()
        .flatten()
        .cloned();
    known.then_some(first).into_iter().chain(more).collect()
}

/// `config` with exactly `keys`.
fn with(config: &Value, keys: Vec<Value>) -> Value {
    let mut config = config.clone();
    let object = config.as_object_mut().expect("wallet config");
    for field in KEY_FIELDS.into_iter().chain(["more_keys"]) {
        object.remove(field);
    }
    let mut keys = keys.into_iter();
    if let Some(Value::Object(first)) = keys.next() {
        object.extend(first);
    }
    let more: Vec<Value> = keys.collect();
    if !more.is_empty() {
        object.insert("more_keys".into(), json!(more));
    }
    config
}

/// The descriptors one key of the wallet watches.
fn watches(config: &Value, key: &Value) -> Result<Vec<String>, AppError> {
    let mut alone = key.clone();
    for field in ["chain", "network"] {
        alone[field] = config[field].clone();
    }
    let plan = descriptors::load(&alone)
        .map_err(descriptors::Error::into_app)?
        .ok_or_else(|| {
            AppError::new(
                "validation",
                "A bare extended public key needs its script type",
            )
        })?;
    Ok(plan
        .branches
        .iter()
        .map(descriptors::Branch::selected_descriptor)
        .collect())
}

/// A key's public identity: what it watches, never the key.
fn describe(config: &Value, key: &Value) -> Result<(String, Vec<&'static str>), AppError> {
    let mut hash = Sha256::new();
    let mut types = vec![];
    for text in watches(config, key)? {
        let kind = script_type(&text);
        if !types.contains(&kind) {
            types.push(kind);
        }
        hash.update(text.as_bytes());
        hash.update([0]);
    }
    let id = hash.finalize()[..6]
        .iter()
        .map(|b| format!("{b:02x}"))
        .collect();
    Ok((id, types))
}
fn script_type(descriptor: &str) -> &'static str {
    match descriptor {
        d if d.starts_with("tr(") => "p2tr",
        d if d.starts_with("wpkh(") => "p2wpkh",
        d if d.starts_with("sh(wpkh(") => "p2sh-p2wpkh",
        d if d.starts_with("pkh(") => "p2pkh",
        _ => "script",
    }
}

/// Whether the wallet can hold keys: it is on chain and has no other live source.
fn takes_keys(w: &Wallet) -> bool {
    TAKES_KEYS.contains(&w.kind.as_str())
        && config::optional_text(w.config.get("sync_source")).is_none()
        && w.config["chain"] != "liquid"
}

/// Whether [`remove`] lets one of `keys` keys go: another source must stay, and
/// an imported history needs every key it moved coins through.
fn removable(keys: usize, histories: usize, used: bool) -> bool {
    if keys > 1 {
        histories == 0 || !used
    } else {
        histories > 0
    }
}

/// The wallet's sources: its keys as `{id, script_types, used, removable}` (no
/// key, xpub or descriptor), the formats of its imported histories, whether it
/// `takes_keys`, how many transactions of a history the synced keys do not
/// explain (any means that a key is missing), and the other wallet of the book
/// that is this one (`twice`).
pub(super) fn list(conn: &Connection, w: &Wallet) -> Result<Value, AppError> {
    let histories = histories(conn, w)?;
    let all = stored(&w.config);
    let mut keys = vec![];
    for key in &all {
        let (id, types) = describe(&w.config, key)?;
        let used = used(conn, w, key)?;
        let removable = removable(all.len(), histories.len(), used);
        keys.push(json!({"id": id, "script_types": types, "used": used, "removable": removable}));
    }
    let synced = !keys.is_empty()
        && w.config
            .get("last_synced_at")
            .is_some_and(descriptors::truthy);
    let unexplained: i64 = conn
        .query_row(
            "SELECT count(*) FROM transactions t WHERE t.wallet_id=?1 AND ?2 AND t.excluded=0
             AND t.confirmed_at IS NOT NULL AND json_valid(t.raw_json)
             AND json_extract(t.raw_json,'$.source')='wasabi_gethistory'
             AND t.confirmed_at<coalesce(?3,'')
             AND NOT EXISTS (SELECT 1 FROM chain_observation_provenance o WHERE o.transaction_id=t.id)",
            params![w.id, synced, w.config["last_synced_at"].as_str()],
            |r| r.get(0),
        )
        .map_err(database_error)?;
    let twice = same::duplicate_wallets(conn, &w.profile_id)?
        .into_iter()
        .find_map(|double| {
            let other =
                |id: &str, name: &str| json!({"wallet_id": double[id], "wallet": double[name], "certain": double["certain"]});
            if double["wallet_id"] == w.id.as_str() {
                Some(other("same_as_id", "same_as"))
            } else {
                (double["same_as_id"] == w.id.as_str()).then(|| other("wallet_id", "wallet"))
            }
        });
    Ok(json!({
        "keys": keys, "histories": histories, "unexplained": unexplained,
        "takes_keys": takes_keys(w), "twice": twice,
    }))
}

/// Whether a transaction the chain showed for this wallet pays or spends one
/// of the key's addresses. A mistyped or foreign key has none.
fn used(conn: &Connection, w: &Wallet, key: &Value) -> Result<bool, AppError> {
    let mut alone = key.clone();
    for field in ["chain", "network", "gap_limit"] {
        alone[field] = w.config[field].clone();
    }
    let Some(plan) = descriptors::load(&alone).map_err(descriptors::Error::into_app)? else {
        return Ok(false);
    };
    // The gap limit can be lower than when a payment was found.
    let known: Option<i64> = conn
        .query_row(
            "SELECT max(n) FROM (
               SELECT max(address_index) AS n FROM wallet_utxos WHERE wallet_id=?1
               UNION ALL SELECT max(cast(used.value AS integer)) FROM freshness_source_states f
                 JOIN json_each(CASE WHEN json_valid(f.checkpoint_json) THEN f.checkpoint_json
                   ELSE '{}' END,'$.highest_used') used
                 WHERE f.source_key='onchain_wallet:'||?1)",
            [&w.id],
            |r| r.get(0),
        )
        .map_err(database_error)?;
    let known = known.map_or(0, |n| u32::try_from(n).unwrap_or(0).min(20_000) + 1);
    let near = plan.gap_limit.max(known);
    for (from, to) in [(0, near), (near, near.max(1_000))] {
        let scripts = plan
            .derive(None, from, to)
            .map_err(descriptors::Error::into_app)?;
        let scripts: Vec<&str> = scripts
            .iter()
            .filter_map(|target| target["script_pubkey"].as_str())
            .collect();
        let found: bool = conn
            .query_row(
                "SELECT EXISTS(SELECT 1 FROM transactions t
                   JOIN json_each(CASE WHEN typeof(t.raw_json)='text' AND json_valid(t.raw_json)
                     THEN t.raw_json ELSE '{}' END,'$.observer_owned_scripts') owned
                   WHERE t.wallet_id=?1 AND owned.value IN (SELECT value FROM json_each(?2)))",
                params![w.id, json!(scripts).to_string()],
                |r| r.get(0),
            )
            .map_err(database_error)?;
        if found {
            return Ok(true);
        }
    }
    Ok(false)
}

pub(super) fn add(
    conn: &Connection,
    profile_id: &str,
    wallet: &str,
    material: &str,
    script_type: Option<&str>,
) -> Result<Py, AppError> {
    let w = load(conn, profile_id, wallet)?;
    let key = key_material(material, script_type, w.config["network"].as_str())?;
    put(conn, &w, key)
}

fn put(conn: &Connection, w: &Wallet, key: Value) -> Result<Py, AppError> {
    if !takes_keys(w) {
        return Err(
            AppError::new("validation", "This wallet cannot take a key").with_hint(
                "Keys can be added to on-chain Bitcoin wallets that fill from files or keys.",
            ),
        );
    }
    let mut keys = stored(&w.config);
    let kind = if w.config.get("descriptor").is_some_and(descriptors::truthy)
        || keys.is_empty() && key.get("descriptor").is_some_and(descriptors::truthy)
    {
        "descriptor"
    } else {
        "xpub"
    };
    keys.push(key);
    let mut config = with(&w.config, keys);
    // The key's own history replaces a file read again on every sync. Its
    // rows, and the runs that brought them, stay.
    for field in ["source_file", "source_format"] {
        config.as_object_mut().expect("wallet config").remove(field);
    }
    store(conn, w, kind, config)
}

/// Adds those of `keys` that the wallet does not watch yet, and says how many.
pub(super) fn complete(
    conn: &Connection,
    profile_id: &str,
    wallet: &str,
    keys: Vec<Value>,
) -> Result<Py, AppError> {
    let mut added = 0;
    for key in keys {
        let w = load(conn, profile_id, wallet)?;
        let mut watched = vec![];
        for known in stored(&w.config) {
            watched.extend(watches(&w.config, &known)?);
        }
        if !watches(&w.config, &key)?
            .iter()
            .all(|text| watched.contains(text))
        {
            put(conn, &w, key)?;
            added += 1;
        }
    }
    Ok(projection(&json!({ "added": added })))
}

pub(super) fn remove(
    conn: &kassiber_store::WriteLock<'_>,
    profile_id: &str,
    wallet: &str,
    id: Option<&str>,
) -> Result<Py, AppError> {
    let w = load(conn, profile_id, wallet)?;
    let mut keys = stored(&w.config);
    let Some(id) = id else {
        if !keys.is_empty() {
            forget_saved_config(conn, &w)?;
        }
        return store_keys(conn, &w, vec![]);
    };
    let mut found = None;
    for (n, key) in keys.iter().enumerate() {
        if describe(&w.config, key)?.0 == id {
            found = Some(n);
        }
    }
    let Some(found) = found else {
        return Err(AppError::new("not_found", "This wallet has no such key")
            .with_hint("Open the wallet again to see its current sources."));
    };
    if keys.len() > 1
        && !removable(
            keys.len(),
            histories(conn, &w)?.len(),
            used(conn, &w, &keys[found])?,
        )
    {
        return Err(
            AppError::new("validation", "This wallet's history needs all of its keys").with_hint(
                "Remove all keys to keep only the imported history, or delete the wallet.",
            ),
        );
    }
    keys.remove(found);
    forget_saved_config(conn, &w)?;
    store_keys(conn, &w, keys)
}

/// Stores the wallet with exactly `keys`; without any, as the file wallet its
/// histories make it.
fn store_keys(conn: &Connection, w: &Wallet, keys: Vec<Value>) -> Result<Py, AppError> {
    let left = !keys.is_empty();
    let mut config = with(&w.config, keys);
    let kind = if left {
        if config.get("descriptor").is_some_and(descriptors::truthy) {
            "descriptor"
        } else {
            "xpub"
        }
    } else {
        let Some(format) = histories(conn, w)?.pop() else {
            return Err(
                AppError::new("validation", "This key is the wallet's only source")
                    .with_hint("Delete the wallet instead, or add another source first."),
            );
        };
        for field in ["backend", "gap_limit", "last_synced_at"] {
            config.as_object_mut().expect("wallet config").remove(field);
        }
        match format.as_str() {
            "wasabi_bundle" => {
                config["source_format"] = json!(format);
                "wasabi"
            }
            "ledgerlive_csv" => "ledgerlive",
            _ => "custom",
        }
    };
    store(conn, w, kind, config)
}

/// The formats of the histories imported into the wallet, oldest first. A run
/// that only added to transactions the chain already showed leaves no batch
/// behind, so a wallet with keys also remembers its formats (`HISTORIES`).
fn histories(conn: &Connection, w: &Wallet) -> Result<Vec<String>, AppError> {
    let mut formats: Vec<String> = conn
        .prepare("SELECT source_format FROM import_batches WHERE wallet_id=? GROUP BY 1 ORDER BY max(imported_at)")
        .map_err(database_error)?
        .query_map([&w.id], |r| r.get(0))
        .map_err(database_error)?
        .collect::<Result<_, _>>()
        .map_err(database_error)?;
    for format in w.config[HISTORIES].as_array().into_iter().flatten() {
        let format = descriptors::text(format);
        if !formats.contains(&format) {
            formats.push(format);
        }
    }
    Ok(formats)
}

/// Remembers that a history of `format` came into a wallet that has keys.
pub(crate) fn remember_history(
    conn: &Connection,
    wallet: &str,
    format: &str,
) -> Result<(), AppError> {
    let (kind, raw): (String, Option<String>) = conn
        .query_row(
            "SELECT kind,config_json FROM wallets WHERE id=?",
            [wallet],
            |r| Ok((r.get(0)?, r.get(1)?)),
        )
        .map_err(database_error)?;
    let Some(mut config) = raw
        .filter(|_| ["descriptor", "xpub"].contains(&kind.as_str()))
        .and_then(|raw| serde_json::from_str::<Value>(&raw).ok())
        .filter(Value::is_object)
    else {
        return Ok(());
    };
    let mut formats = config[HISTORIES].as_array().cloned().unwrap_or_default();
    if formats.iter().any(|known| known == format) {
        return Ok(());
    }
    formats.push(json!(format));
    config[HISTORIES] = json!(formats);
    conn.execute(
        "UPDATE wallets SET config_json=? WHERE id=?",
        params![config::stored_json(&config), wallet],
    )
    .map_err(database_error)?;
    Ok(())
}

/// `into`'s configuration with the sources of `from` as well.
pub(super) fn union(conn: &Connection, into: &Wallet, from: &Wallet) -> Result<Value, AppError> {
    let mut all = stored(&into.config);
    let mut known = vec![];
    for key in &all {
        known.push(describe(&into.config, key)?.0);
    }
    for key in stored(&from.config) {
        if !known.contains(&describe(&from.config, &key)?.0) {
            all.push(key);
        }
    }
    let keyed = !all.is_empty();
    let mut config = with(&into.config, all);
    if keyed {
        let mut formats = histories(conn, into)?;
        for format in histories(conn, from)? {
            if !formats.contains(&format) {
                formats.push(format);
            }
        }
        config[HISTORIES] = json!(formats);
        for field in ["source_file", "source_format"] {
            config.as_object_mut().expect("wallet config").remove(field);
        }
    }
    for field in ["wasabi_metadata", "backend", "birthday"] {
        if config.get(field).is_none_or(Value::is_null) {
            if let Some(value) = from.config.get(field).filter(|v| !v.is_null()) {
                config[field] = value.clone();
            }
        }
    }
    Ok(config)
}

/// Keeps builds out of the book that would read only the first key.
pub(super) fn mark(conn: &Connection, profile_id: &str, config: &Value) -> Result<(), AppError> {
    if config.get("more_keys").is_some_and(descriptors::truthy) {
        kassiber_store::semantics::mark_wallet_keys(conn, profile_id).map_err(database_error)?;
    }
    Ok(())
}

/// Whether the wallet still has every key it ever watched. A retired one
/// proves ownership of its addresses, so it must not go with the wallet.
pub(super) fn all_current(conn: &Connection, w: &Wallet) -> Result<bool, AppError> {
    let current = stored(&w.config);
    let retired: Vec<String> = conn
        .prepare("SELECT private_material_json FROM wallet_policy_epochs WHERE wallet_id=? AND status='retired'")
        .map_err(database_error)?
        .query_map([&w.id], |r| r.get(0))
        .map_err(database_error)?
        .collect::<Result<_, _>>()
        .map_err(database_error)?;
    Ok(retired.iter().all(|text| {
        serde_json::from_str::<Value>(text)
            .is_ok_and(|config| stored(&config).iter().all(|key| current.contains(key)))
    }))
}

/// Everything the wallet's readable keys watch.
pub(super) fn watched(config: &Value) -> std::collections::BTreeSet<String> {
    stored(config)
        .iter()
        .filter_map(|key| watches(config, key).ok())
        .flatten()
        .collect()
}

/// `config` and the kind it gives `w`, when it is one [`store`] takes.
pub(super) fn accepted(
    conn: &Connection,
    w: &Wallet,
    config: Value,
) -> Result<(String, Value), AppError> {
    let has = |field: &str| config.get(field).is_some_and(descriptors::truthy);
    let kind = if has("descriptor") {
        "descriptor"
    } else if has("xpub") {
        "xpub"
    } else {
        &w.kind
    };
    let checked = network::new_config(conn, &w.profile_id, kind, config.clone())?;
    config::validate(kind, &checked)?;
    descriptors::load(&checked).map_err(descriptors::Error::into_app)?;
    Ok((kind.to_owned(), config))
}

pub(super) fn store(
    conn: &Connection,
    w: &Wallet,
    kind: &str,
    config: Value,
) -> Result<Py, AppError> {
    let config = network::new_config(conn, &w.profile_id, kind, config)?;
    let config = config::validate(kind, &config)?;
    let has_history: bool = conn
        .query_row(
            "SELECT EXISTS(SELECT 1 FROM transactions WHERE wallet_id=?)",
            [&w.id],
            |r| r.get(0),
        )
        .map_err(database_error)?;
    network::guard(
        conn,
        &w.profile_id,
        &config,
        has_history.then_some(&w.config),
    )?;
    if has_history {
        network::guard_history(conn, &w.profile_id, &w.id, &config)?;
    }
    conn.execute(
        "UPDATE wallets SET kind=?,config_json=? WHERE id=?",
        params![kind, config::stored_json(&config), w.id],
    )
    .map_err(database_error)?;
    kassiber_store::semantics::mark_wallet_keys(conn, &w.profile_id).map_err(database_error)?;
    refresh(conn, w, &config, true)?;
    invalidate_journals(conn, &w.profile_id)?;
    details(&load(conn, &w.profile_id, &w.id)?)
}
