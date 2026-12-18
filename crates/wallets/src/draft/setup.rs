//! Turn independently supplied account public keys into a reviewed output policy.
//! Never interpolate user-supplied descriptor fragments into a policy.
use super::script::Script;
use super::*;
use bitcoin::bip32::{DerivationPath, Fingerprint, Xpub};
use std::collections::BTreeSet;

fn bad() -> AppError {
    AppError::new(
        "signer_invalid",
        "Check the account public key, its master fingerprint, network and derivation path.",
    )
}

fn account_key(s: &str, main: bool, script: Script) -> Result<Xpub> {
    if !(100..=120).contains(&s.len()) || !s.is_ascii() {
        return Err(bad());
    }
    let mut raw = bitcoin::base58::decode_check(s).map_err(|_| bad())?;
    if raw.len() != 78 {
        return Err(bad());
    }
    let version = if main { 0x0488b21eu32 } else { 0x043587cf };
    let slip = match (main, script) {
        (true, Script::Wpkh) => 0x04b24746u32,
        (false, Script::Wpkh) => 0x045f1cf6,
        (true, Script::Wsh) => 0x02aa7ed3,
        (false, Script::Wsh) => 0x02575483,
        (true, Script::ShWpkh) => 0x049d7cb2,
        (false, Script::ShWpkh) => 0x044a5262,
        (true, Script::ShWsh) => 0x0295b43f,
        (false, Script::ShWsh) => 0x024289ef,
        _ => version,
    };
    if raw[..4] == slip.to_be_bytes() {
        raw[..4].copy_from_slice(&version.to_be_bytes());
    }
    if raw[..4] != version.to_be_bytes() {
        return Err(bad());
    }
    Xpub::decode(&raw).map_err(|_| bad())
}

// BIP129 round one. A coordinator receives only the public record. A
// missing or invalid proof must never be treated as an ordinary xpub.
fn bsms_key(source: &str, main: bool, script: Script) -> Result<&str> {
    let parts: Vec<_> = source.lines().collect();
    let ["BSMS 1.0", "00", origin, label, proof] = parts.as_slice() else {
        return Err(bad());
    };
    if label.chars().count() > 80 || label.chars().any(char::is_control) || !origin.starts_with('[')
    {
        return Err(bad());
    }
    let (_, public) = origin.split_once(']').ok_or_else(bad)?;
    let account = account_key(public, main, script)?;
    let signature =
        bitcoin::sign_message::MessageSignature::from_base64(proof).map_err(|_| bad())?;
    if signature.to_base64() != *proof {
        return Err(bad());
    }
    let hash = bitcoin::sign_message::signed_msg_hash(&parts[..4].join("\n"));
    let recovered = signature
        .recover_pubkey(&bitcoin::secp256k1::Secp256k1::verification_only(), hash)
        .map_err(|_| bad())?;
    if recovered.inner != account.public_key {
        return Err(bad());
    }
    Ok(origin)
}

fn account_origin(
    row: &Value,
    main: bool,
    script: Script,
) -> Result<(Fingerprint, DerivationPath, Xpub)> {
    let source = row["key"]
        .as_str()
        .filter(|s| s.len() <= 32768)
        .ok_or_else(bad)?
        .trim();
    let source = if Script::choices(true).contains(&script) && source.starts_with("BSMS ") {
        bsms_key(source, main, script)?
    } else {
        source
    };
    let mut fp = row["fingerprint"].as_str().unwrap_or("").trim();
    let mut path = row["path"].as_str().unwrap_or("").trim();
    let mut xpub = source;
    let data: Value;
    let mut supplied = None;
    if let Some(record) = source.strip_prefix('[') {
        let (origin, public) = record.split_once(']').ok_or_else(bad)?;
        supplied = Some(origin.split_once('/').ok_or_else(bad)?);
        xpub = public;
    } else if source.starts_with('{') {
        data = serde_json::from_str(source).map_err(|_| bad())?;
        let section = match script {
            Script::Wpkh => "bip84",
            Script::ShWpkh => "bip49",
            Script::Pkh => "bip44",
            Script::Tr => "bip86",
            Script::Wsh => "bip48_2",
            Script::ShWsh => "bip48_1",
            Script::Sh => "bip45",
        };
        let item = data.get(section).unwrap_or(&data);
        let field = |names: &[&str]| names.iter().find_map(|name| item[*name].as_str());
        // Coldcard generic JSON, multisig JSON and standard keystore exports.
        let origin = data["xfp"]
            .as_str()
            .or_else(|| field(&["masterFingerprint", "master_fingerprint", "xfp"]))
            .ok_or_else(bad)?;
        let deriv = if Script::choices(true).contains(&script) && data[script.id()].is_string() {
            xpub = data[script.id()].as_str().ok_or_else(bad)?;
            data[format!("{}_deriv", script.id())].as_str()
        } else {
            xpub = field(&["xpub", "extendedPublicKey"]).ok_or_else(bad)?;
            field(&["deriv", "derivation", "path"])
        };
        supplied = Some((origin, deriv.ok_or_else(bad)?));
    }
    let parse_path = |s: &str| DerivationPath::from_str(s).map_err(|_| bad());
    if let Some((finger, deriv)) = supplied {
        if (!fp.is_empty() && !fp.eq_ignore_ascii_case(finger))
            || (!path.is_empty() && parse_path(path)? != parse_path(deriv)?)
        {
            return Err(bad());
        }
        fp = finger;
        path = deriv;
    }
    let fp = Fingerprint::from_str(fp).map_err(|_| bad())?;
    let path = parse_path(path)?;
    let xpub = account_key(xpub, main, script)?;
    let custom =
        row["custom_path"] == true && row["path"].as_str().is_some_and(|s| !s.trim().is_empty());
    if !script.accepts(&path, main, custom)
        || xpub.depth as usize != path.len()
        || (path.len() == 1 && xpub.parent_fingerprint != fp)
        || Some(&xpub.child_number) != path.as_ref().last()
    {
        return Err(bad());
    }
    Ok((fp, path, xpub))
}

// Message proofs and native device display retain their own narrow policy.
#[cfg(feature = "pro")]
pub(super) fn key(
    row: &Value,
    main: bool,
    multi: bool,
) -> Result<(Fingerprint, DerivationPath, Xpub)> {
    account_origin(row, main, Script::choices(multi)[0])
}

pub fn preview(conn: &Connection, args: &Value) -> Result<Value> {
    kassiber_setup::networks::read_snapshot(conn, || preview_inner(conn, args))
}

fn preview_inner(conn: &Connection, args: &Value) -> Result<Value> {
    let context = kassiber_setup::context::snapshot(conn)?;
    let profile = py_str(get(&context, "profile_id").ok_or_else(stale)?);
    let Some((network_id, instance)) = network::binding(conn, &profile)? else {
        // Only the initial lookup can tell setup to offer a book binding.
        // Other operations keep their existing wallet-policy refusal.
        return Err(if args == &json!({}) {
            AppError::new(
                "book_network_unbound",
                "This book has no Bitcoin network binding.",
            )
        } else {
            unsupported()
        });
    };
    let network = bdk_state::network(&network_id)?;
    if network_id == "regtest" && instance.as_deref().is_none_or(str::is_empty) {
        return Err(unsupported());
    }
    if args == &json!({}) {
        return Ok(json!({"network":network_id}));
    }
    #[cfg(feature = "pro")]
    if let Some(id) = args["wallet"].as_str() {
        if args["summary"] == true {
            return signers::summary(
                conn,
                id,
                args["include_names"] == true,
                args["include_queue"] == true,
            );
        }
        let (wallet, gap) = synced_with_gap(conn, &profile, id, &network_id, instance.as_deref())?;
        let chain = KeychainKind::External;
        let start = wallet
            .spk_index()
            .last_used_index(chain)
            .map_or(0, |i| i + 1);
        let limit = start.saturating_add(gap).min(1 << 31);
        let requested = args
            .get("receive_index")
            .map(|v| {
                v.as_u64()
                    .filter(|n| {
                        (u64::from(start)..u64::from(limit)).contains(n)
                            && args.get("inspect").is_none()
                            && args.get("address_page").is_none()
                    })
                    .ok_or_else(invalid)
            })
            .transpose()?;
        if let Some(page) = args.get("address_page") {
            if args.get("display_address").is_some() || args.get("inspect").is_some() {
                return Err(invalid());
            }
            return address_page(&wallet, id, &network_id, page, false);
        }
        let workspace = organize::read(conn, &profile, id)?;
        let fresh =
            |from: u32| (from..limit).find(|i| workspace["address"][format!("0/{i}")].is_null());
        let (branch, next) = if let Some(which) = args.get("inspect") {
            let (branch, chain, index) = location(which)?;
            let address = wallet.peek_address(chain, index);
            if which["address"] != address.address.to_string() || which["network"] != network_id {
                return Err(stale());
            }
            (branch, address)
        } else {
            (
                0,
                if let Some(i) = requested {
                    wallet.peek_address(chain, i as u32)
                } else {
                    wallet.peek_address(
                        chain,
                        fresh(start).ok_or_else(|| {
                            AppError::new(
                                "receive_gap",
                                "All receive addresses within the scan window have been assigned.",
                            )
                        })?,
                    )
                },
            )
        };
        let desc = wallet.public_descriptor(KeychainKind::External).to_string();
        let (required, keys) = policy(&desc, 0)?;
        let multi = keys.len() > 1;
        let mut result = json!({"wallet":id,"network":network_id,"address":next.address.to_string(),
            "branch":branch,"index":next.index,"required":required,"total":keys.len()});
        let taproot = desc.starts_with("tr(");
        if taproot {
            result["taproot"] = json!(true);
        }
        let following = start.max(next.index + 1);
        if let Some(following) = fresh(following).filter(|_| args.get("inspect").is_none()) {
            result["next_index"] = json!(following);
        }
        if args.get("message").is_none() && args.get("display_address").is_none() {
            // Bind an independent comparison to the exact account displayed.
            // A receive preview can also support policies without a unique roster.
            if let Ok(snapshot) = signers::policy_snapshot(conn, id) {
                signers::history::attach(
                    conn,
                    id,
                    &profile,
                    &snapshot,
                    &mut result,
                    Some((branch as u8, next.index)),
                )?;
                result["account_id"] = json!(snapshot.account_id);
                result["policy_id"] = json!(snapshot.policy_id);
            }
            let entry = &workspace["address"][format!("{branch}/{}", next.index)];
            if entry["address"] == result["address"] {
                result["label"] = entry["label"].clone();
            }
            let mut last = None;
            for coin in wallet
                .list_output()
                .filter(|c| c.keychain == next.keychain && c.derivation_index == next.index)
            {
                match coin.chain_position {
                    ChainPosition::Confirmed { anchor, .. } => {
                        last = Some(last.unwrap_or(0u64).max(anchor.confirmation_time))
                    }
                    ChainPosition::Unconfirmed { .. } => result["pending"] = json!(true),
                }
            }
            if let Some(seconds) = last {
                result["last_used"] = json!(crate::time::from_unix(&seconds.into()));
            }
        }
        if args.get("inspect").is_some() {
            result["inspected"] = json!(true);
            if args.get("display_address").is_none() && args.get("message").is_none() {
                let tip = wallet.latest_checkpoint().block_id().height;
                let mut coins = Vec::new();
                for coin in wallet
                    .list_unspent()
                    .filter(|c| c.keychain == next.keychain && c.derivation_index == next.index)
                {
                    let ChainPosition::Confirmed { anchor, .. } = coin.chain_position else {
                        continue;
                    };
                    let Some(depth) = tip.checked_sub(anchor.block_id.height) else {
                        continue;
                    };
                    if wallet.is_outpoint_locked(coin.outpoint)
                        || coin.txout.script_pubkey != next.address.script_pubkey()
                        || wallet
                            .get_tx(coin.outpoint.txid)
                            .is_none_or(|tx| tx.tx_node.tx.is_coinbase() && depth < 99)
                    {
                        continue;
                    }
                    coins.push(json!({"asset":"BTC","confirmation_status":"confirmed","amount_sat":coin.txout.value.to_sat(),
                        "outpoint":coin.outpoint.to_string()}));
                    if coins.len() > 500 {
                        coins.pop();
                        result["more_coins"] = json!(true);
                        break;
                    }
                }
                result["utxos"] = json!(coins);
            }
        }
        if let Some(message) = args.get("message") {
            if multi
                || (taproot && args.get("display_address").is_some())
                || args.get("inspect").is_none()
            {
                return Err(unsupported());
            }
            let message = message
                .as_str()
                .filter(|m| {
                    (1..=240).contains(&m.len())
                        && m.trim() == *m
                        && m.bytes().all(|c| (32..=126).contains(&c))
                })
                .ok_or_else(invalid)?;
            if args.get("display_address").is_none() {
                if args["bip322_request"] == true && args.get("signature").is_none() {
                    result["challenge"] = json!(bip322::request(
                        &next.address,
                        message,
                        &keys[0],
                        branch,
                        next.index
                    )?);
                    return Ok(result);
                }
                let proof = args["signature"].as_str().ok_or_else(invalid)?;
                if !taproot && verify_message(&next.address, network, message, proof).is_ok() {
                    result["verified"] = json!(true);
                } else {
                    result["simple"] =
                        json!(bip322::verify(&next.address, message, proof).ok_or_else(invalid)?);
                    result["verified"] = json!(true);
                }
                return Ok(result);
            }
            if args.get("signature").is_some() {
                return Err(invalid());
            }
        } else if args.get("signature").is_some() {
            return Err(invalid());
        }
        // A watch-only import can lack key origins. Keep local receive and
        // manual comparison available without offering an unsafe USB path.
        let mut accounts = std::collections::BTreeMap::new();
        for descriptor in &keys {
            let DescriptorPublicKey::XPub(x) = descriptor else {
                continue;
            };
            let Some((fp, path)) = &x.origin else {
                continue;
            };
            let row = json!({"key":x.xkey.to_string(),"fingerprint":fp.to_string(),"path":path.to_string()});
            if (taproot || key(&row, network_id == "main", multi).is_ok())
                && accounts.insert(fp.to_string(), row).is_some()
            {
                return Err(unsupported());
            }
        }
        result["device_display"] =
            json!(!taproot && accounts.len() == keys.len() && network_id != "regtest");
        if accounts.len() == keys.len() {
            let paths = accounts
                .values()
                .map(|r| r["path"].as_str().unwrap_or_default())
                .collect::<BTreeSet<_>>();
            if let Some(path) = paths.first().filter(|_| paths.len() == 1) {
                result["path"] = json!(format!("m/{path}/{branch}/{}", next.index));
            }
        }
        // Return account material only on a second, explicitly bound request.
        if let Some(display) = args.get("display_address") {
            if result["device_display"] != true
                || display != &result["address"]
                || args["index"] != result["index"]
                || args["network"] != network_id
            {
                return Err(stale());
            }
            result["accounts"] = json!(accounts);
            result["policy"] = json!(desc
                .split('#')
                .next()
                .ok_or_else(unsupported)?
                .replace("/0/*", "/<0;1>/*"));
        }
        return Ok(result);
    }
    let rows = args["signers"].as_array().ok_or_else(bad)?;
    let k = args["required"].as_u64().ok_or_else(bad)? as usize;
    if rows.is_empty() || !(1..=rows.len()).contains(&k) || args["network"] != network_id {
        return Err(bad());
    }
    let multi = rows.len() > 1;
    let choices = Script::choices(multi);
    let script = match args.get("script_type") {
        None => choices[0],
        Some(id) => *choices.iter().find(|s| id == s.id()).ok_or_else(bad)?,
    };
    if rows.len() > script.max_signers() {
        return Err(bad());
    }
    let mut fingerprints = BTreeSet::new();
    let mut keys = BTreeSet::new();
    let mut origins = vec![];
    let mut summary = vec![];
    let mut names = BTreeSet::new();
    for (i, row) in rows.iter().enumerate() {
        let name = row
            .get("name")
            .map(signers::name)
            .transpose()?
            .unwrap_or_default();
        if !name.is_empty() && !names.insert(name.to_lowercase()) {
            return Err(AppError::new(
                "signer_name",
                "Signer names must be distinct.",
            ));
        }
        let (fp, path, xpub) = account_origin(row, network_id == "main", script).map_err(|e| {
            e.with_details(kassiber_envelope::dict([(
                "slot",
                kassiber_pyjson::Value::from((i + 1) as i64),
            )]))
        })?;
        if !fingerprints.insert(fp) || !keys.insert(xpub.public_key) {
            return Err(AppError::new(
                "signer_duplicate",
                "Each signer must have a distinct key and fingerprint.",
            ));
        }
        let path = path.to_string();
        let path = path.trim_start_matches("m/");
        origins.push(format!("[{fp}/{path}]{xpub}"));
        summary.push(json!({"bsms_verified":row["key"].as_str().is_some_and(|s|s.trim().starts_with("BSMS ")), "name":name,"fingerprint":fp.to_string(),"path":format!("m/{path}"),"key_id":xpub.fingerprint().to_string()}));
    }
    let build = |branch| -> Result<Descriptor<DescriptorPublicKey>> {
        let keys = origins
            .iter()
            .map(|key| format!("{key}/{branch}/*"))
            .collect::<Vec<_>>()
            .join(",");
        let body = match script {
            Script::Pkh => format!("pkh({keys})"),
            Script::Wpkh => format!("wpkh({keys})"),
            Script::ShWpkh => format!("sh(wpkh({keys}))"),
            Script::Tr => format!("tr({keys})"),
            Script::Sh => format!("sh(sortedmulti({k},{keys}))"),
            Script::Wsh => format!("wsh(sortedmulti({k},{keys}))"),
            Script::ShWsh => format!("sh(wsh(sortedmulti({k},{keys})))"),
        };
        let descriptor = Descriptor::from_str(&body).map_err(|_| bad())?;
        descriptor.sanity_check().map_err(|_| bad())?;
        Ok(descriptor)
    };
    let receive = build(0)?;
    let change = build(1)?;
    let wallet = Wallet::create(receive.to_string(), change.to_string())
        .network(network)
        .create_wallet_no_persist()
        .map_err(|_| bad())?;
    let mut result = json!({"network":network_id,"script_type":script.id(),"signers":summary,"required":k,
        "material":format!("{receive}\n{change}"),
        "receive":wallet.peek_address(KeychainKind::External,0).address.to_string(),
        "change":wallet.peek_address(KeychainKind::Internal,0).address.to_string()});
    if multi {
        let body = receive.to_string();
        let template = body
            .split('#')
            .next()
            .ok_or_else(bad)?
            .replace("/0/*", "/**");
        if template.replace("/**", "/1/*")
            != change.to_string().split('#').next().ok_or_else(bad)?
        {
            return Err(bad());
        }
        result["bsms"] = json!(signers::coordinator(
            &template,
            result["receive"].as_str().ok_or_else(bad)?
        )?);
    }
    Ok(result)
}

// BIP137 native SegWit compact signatures. rust-bitcoin's message helper
// understands the legacy header, so translate only the four P2WPKH values.
#[cfg(feature = "pro")]
fn verify_message(
    address: &Address,
    network: bitcoin::Network,
    message: &str,
    proof: &str,
) -> Result<()> {
    let recovered = recover_message(message, proof, true)?;
    let derived = Address::p2wpkh(&bitcoin::CompressedPublicKey(recovered.inner), network);
    if &derived != address {
        return Err(invalid());
    }
    Ok(())
}

// A signer test proves control of an exact compressed key, without
// asserting an address type. Address proofs still require native SegWit.
#[cfg(feature = "pro")]
pub(super) fn recover_message(
    message: &str,
    proof: &str,
    native_only: bool,
) -> Result<bitcoin::PublicKey> {
    use bitcoin::{
        base64::{engine::general_purpose::STANDARD, Engine},
        sign_message::{signed_msg_hash, MessageSignature},
    };
    if proof.len() != 88 {
        return Err(invalid());
    }
    let mut raw = STANDARD.decode(proof).map_err(|_| invalid())?;
    if raw.len() != 65
        || !(31..=42).contains(&raw[0])
        || (native_only && raw[0] < 39)
        || STANDARD.encode(&raw) != proof
    {
        return Err(invalid());
    }
    raw[0] = 31 + (raw[0] - 31) % 4;
    MessageSignature::from_slice(&raw)
        .map_err(|_| invalid())?
        .recover_pubkey(
            &bitcoin::secp256k1::Secp256k1::verification_only(),
            signed_msg_hash(message),
        )
        .map_err(|_| invalid())
}

pub(super) fn location(value: &Value) -> Result<(u32, KeychainKind, u32)> {
    let (branch, kind) = match value["branch"].as_u64() {
        Some(0) => (0, KeychainKind::External),
        Some(1) => (1, KeychainKind::Internal),
        _ => return Err(invalid()),
    };
    let index = value["index"]
        .as_u64()
        .filter(|v| *v < 1 << 31)
        .ok_or_else(invalid)?;
    Ok((branch, kind, index as u32))
}

// Bound both the response and the address counters. Iterate the canonical
// graph once per page, including previously spent outputs for usage evidence.
pub(super) fn address_page(
    wallet: &Wallet,
    id: &str,
    network: &str,
    page: &Value,
    export: bool,
) -> Result<Value> {
    let (branch, chain, start) = location(page)?;
    let limit = if export { 1000 } else { 100 };
    let count = page["count"]
        .as_u64()
        .filter(|v| (1..=limit).contains(v))
        .ok_or_else(invalid)? as u32;
    if export && start + count > 1 << 31 {
        return Err(invalid());
    }
    let end = (start + count).min(1 << 31);
    let mut rows = vec![(0u64, 0u64, 0u64); (end - start) as usize];
    for coin in wallet.list_output() {
        if coin.keychain != chain || !(start..end).contains(&coin.derivation_index) {
            continue;
        }
        let (outputs, coins, sat) = &mut rows[(coin.derivation_index - start) as usize];
        *outputs += 1;
        if !coin.is_spent {
            *coins += 1;
            *sat = sat
                .checked_add(coin.txout.value.to_sat())
                .ok_or_else(stale)?;
        }
    }
    let rows = rows
        .into_iter()
        .zip(start..end)
        .map(|((outputs, coins, sat), index)| {
            let addr = wallet.peek_address(chain, index);
            json!({"index":index,"address":addr.address.to_string(),"outputs":outputs,
            "coins":coins,"balance_sat":sat})
        })
        .collect::<Vec<_>>();
    Ok(
        json!({"wallet":id,"network":network,"branch":branch,"start":start,"rows":rows,
        "last_used":wallet.spk_index().last_used_index(chain),"tip":wallet.latest_checkpoint().block_id().height}),
    )
}

pub(super) fn synced(
    conn: &Connection,
    profile: &str,
    id: &str,
    network_id: &str,
    instance: Option<&str>,
) -> Result<Wallet> {
    synced_with_gap(conn, profile, id, network_id, instance).map(|p| p.0)
}

pub(super) fn synced_with_gap(
    conn: &Connection,
    profile: &str,
    id: &str,
    network_id: &str,
    instance: Option<&str>,
) -> Result<(Wallet, u32)> {
    load_synced(conn, profile, id, network_id, instance, false)
}

pub(super) fn load_synced(
    conn: &Connection,
    profile: &str,
    id: &str,
    network_id: &str,
    instance: Option<&str>,
    address_read: bool,
) -> Result<(Wallet, u32)> {
    let observer = observer_state::instance_id(id, id, "descriptor:default");
    let (raw,state,checkpoint):(String,String,String)=conn.query_row(
            "SELECT w.config_json,o.state_json,f.checkpoint_json FROM wallets w
             JOIN chain_observer_instances o ON o.source_wallet_id=w.id AND o.logical_wallet_id=w.id
                AND o.profile_id=w.profile_id AND o.workspace_id=w.workspace_id
             JOIN freshness_source_states f ON f.profile_id=w.profile_id AND f.source_key='onchain_wallet:' || w.id
             WHERE w.profile_id=?1 AND w.id=?2 AND w.kind='descriptor' AND o.id=?3
                AND o.observer_kind='bdk' AND o.source_key='descriptor:default' AND o.state_version=1
                AND o.chain='bitcoin' AND o.network=?4 AND f.status='fresh' AND f.paused=0
                AND f.last_success_at IS NOT NULL AND f.blocking_reports=0",
            params![profile,id,observer,network_id],|r|Ok((r.get(0)?,r.get(1)?,r.get(2)?))
        ).optional().map_err(database_error)?.ok_or_else(stale)?;
    let config = checked_config(conn, profile, &raw, network_id, instance)?;
    let wallet = restore_checked(&state, network_id, &config, address_read)?;
    check_tip(&wallet, id, &checkpoint)?;
    Ok((
        wallet,
        descriptors::load(&config)
            .map_err(|_| unsupported())?
            .ok_or_else(unsupported)?
            .gap_limit,
    ))
}
