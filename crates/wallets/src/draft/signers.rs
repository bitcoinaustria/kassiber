//! Local names and signature evidence, independent of wallet sync and accounting.
//! Labels never enter a descriptor or PSBT. Each event snapshots the names at
//! verification, including blank labels. No claim is made about a human identity.
use super::policy_snapshot::WalletPolicySnapshot;
use super::*;
use kassiber_store::optional::{self, BITCOIN_SIGNERS};
use std::collections::{BTreeMap, BTreeSet};

#[cfg(feature = "pro")]
mod health;
mod hex;
pub(super) mod history;
pub use hex::inspect as transaction_hex;
mod transactions;

type Names = BTreeMap<String, String>;

fn invalid_name() -> AppError {
    AppError::new(
        "signer_name",
        "Choose distinct signer names of up to 40 characters.",
    )
}

pub(super) fn name(value: &Value) -> Result<String> {
    let v = value.as_str().ok_or_else(invalid_name)?;
    if v.chars().count() > 40
        || v.chars()
            .any(|c| !(c.is_alphanumeric() || " .,'’-_/()&".contains(c)))
    {
        return Err(invalid_name());
    }
    Ok(v.trim().to_owned())
}

fn schema(conn: &Connection) -> Result<bool> {
    optional::present(conn, BITCOIN_SIGNERS).map_err(|e| AppError::new(e.code, e.message))
}

/// Read the current validated receive/change policy without deriving addresses,
/// opening a backend, creating tables or touching the signing queue.
pub fn policy_snapshot(conn: &Connection, id: &str) -> Result<WalletPolicySnapshot> {
    kassiber_setup::networks::read_snapshot(conn, || Ok(Roster::configuration(conn, id)?.snapshot))
}

fn digest(data: &Value) -> String {
    Sha256::digest(data.to_string())
        .iter()
        .map(|b| format!("{b:02x}"))
        .collect()
}

struct Roster {
    snapshot: WalletPolicySnapshot,
    wallet: String,
    profile: String,
    network: String,
    instance: Option<String>,
    branches: [String; 2],
    watch_script: Option<&'static str>,
    policy: String,
    names: Names,
    required: usize,
    revision: i64,
}

/// BIP 129 round two. Use the same verified coordinator record before
/// wallet creation and when provisioning a saved wallet.
pub(super) fn coordinator(template: &str, first: &str) -> Result<String> {
    let record = format!("BSMS 1.0\n{template}\n/0/*,/1/*\n{first}\n");
    crate::material::bsms(&record)
        .map_err(|_| unsupported())?
        .ok_or_else(unsupported)?;
    Ok(record)
}

impl Roster {
    // Fingerprints only connect the private desktop roster to the opaque IDs.
    // The local history never needs to persist this mapping.
    fn identity(&self) -> Value {
        let s = &self.snapshot;
        let keys: BTreeMap<_, _> = self.names.keys().zip(&s.key_ids).collect();
        json!({"account":s.account_id,"policy":s.policy_id,"keys":keys,
               "network":s.network,"script":s.script_type,"required":s.required})
    }
    fn public_summary(&self) -> Value {
        let mut view =
            json!({"wallet":self.wallet,"required":self.required,"total":self.names.len()});
        if self.branches[0].starts_with("tr(") {
            view["taproot"] = json!(true);
        }
        if let Some(script) = self.watch_script {
            view["watch_script"] = json!(script);
        }
        view
    }

    // Only the explicit export action returns public wallet material. In
    // particular, history and activity reads stay free of descriptors.
    fn export(&self) -> Result<Value> {
        let [receive, change] = &self.branches;
        let wallet = Wallet::create(receive.clone(), change.clone())
            .network(bdk_state::network(&self.network)?)
            .create_wallet_no_persist()
            .map_err(|_| unsupported())?;
        let first = wallet
            .peek_address(KeychainKind::External, 0)
            .address
            .to_string();
        let body = receive.split('#').next().ok_or_else(unsupported)?;
        let template = body.replace("/0/*", "/**");
        if template.replace("/**", "/1/*") != change.split('#').next().ok_or_else(unsupported)? {
            return Err(unsupported());
        }
        let mut out = json!({"wallet":self.wallet,"policy":self.policy,"names":self.names,"required":self.required,
            "network":self.network,"first":first,"descriptor":format!("{receive}\n{change}\n"),
            "multipath":template.replace("/**","/<0;1>/*")});
        out["change"] = json!(wallet
            .peek_address(KeychainKind::Internal, 0)
            .address
            .to_string());
        if receive.starts_with("sh(") && self.names.len() > 1 {
            out["bsms"] = json!(coordinator(&template, &first)?);
        }
        // The extra device formats below encode only native SegWit.
        if !receive.starts_with("wpkh(") && !receive.starts_with("wsh(") {
            let checked = Descriptor::<DescriptorPublicKey>::from_str(
                out["multipath"].as_str().ok_or_else(unsupported)?,
            )
            .map_err(|_| unsupported())?;
            out["combined"] = json!(format!("{checked}\n"));
            return Ok(out);
        }
        let (_, keys) = policy(receive, 0)?;
        crate::interchange::export(&mut out, keys, self.required, &self.network)
            .map_err(|_| unsupported())?;
        if self.names.len() > 1 {
            out["bsms"] = json!(coordinator(&template, &first)?);
            let (_, keys) = policy(receive, 0)?;
            let mut cc = format!(
                "Name: Kassiber\nPolicy: {} of {}\nFormat: P2WSH\n",
                self.required,
                keys.len()
            );
            for key in keys {
                let DescriptorPublicKey::XPub(x) = key else {
                    return Err(unsupported());
                };
                let Some((fp, path)) = x.origin else {
                    return Ok(out);
                };
                let path = path.to_string();
                let path = path.trim_start_matches("m/");
                if path.is_empty() || x.xkey.depth as usize != path.split('/').count() {
                    return Ok(out);
                }
                cc.push_str(&format!("\nDerivation: m/{path}\n{fp}: {}\n", x.xkey));
            }
            if crate::interchange::multisig_file(&cc).is_ok() {
                out["coldcard"] = json!(cc);
            }
        }
        Ok(out)
    }
    fn load(conn: &Connection, id: &str) -> Result<Self> {
        let roster = Self::configuration(conn, id)?;
        policy(&roster.branches[0], 0)?;
        Ok(roster)
    }
    fn configuration(conn: &Connection, id: &str) -> Result<Self> {
        let context = kassiber_setup::context::snapshot(conn)?;
        let profile = py_str(get(&context, "profile_id").ok_or_else(stale)?);
        let workspace = py_str(get(&context, "workspace_id").ok_or_else(stale)?);
        let (network, instance) = network::binding(conn, &profile)?.ok_or_else(unsupported)?;
        let raw: String = conn
            .query_row(
                "SELECT config_json FROM wallets
             WHERE id=? AND profile_id=? AND workspace_id=? AND kind='descriptor'",
                params![id, profile, workspace],
                |r| r.get(0),
            )
            .optional()
            .map_err(database_error)?
            .ok_or_else(stale)?;
        let config = checked_config(conn, &profile, &raw, &network, instance.as_deref())?;
        let plan = descriptors::load(&config)
            .map_err(|_| unsupported())?
            .ok_or_else(unsupported)?;
        let [receive, change] = plan.branches.as_slice() else {
            return Err(unsupported());
        };
        let account = accounts::branch(&receive.selected_descriptor(), 0)?;
        if plan.chain != "bitcoin"
            || plan.network != network
            || accounts::branch(&change.selected_descriptor(), 1)? != account
        {
            return Err(unsupported());
        }
        let (kind, required, keys) = account;
        let mut names: Names = keys
            .iter()
            .map(|k| (k.master_fingerprint().to_string(), String::new()))
            .collect();
        if names.len() != keys.len() {
            return Err(unsupported());
        }
        let mut material = keys.iter().map(ToString::to_string).collect::<Vec<_>>();
        if !matches!(kind, "wpkh" | "wsh") {
            material.insert(0, kind.to_owned());
        }
        // Keep the existing signer digest byte-for-byte, including the implicit
        // native script tags. Group membership has its own independent binding.
        let policy = digest(&json!([network, instance, required, material]));
        let account_id = digest(&json!(["account/v1", workspace, profile, id]));
        let by_fp: BTreeMap<_, _> = keys
            .iter()
            .map(|k| {
                (
                    k.master_fingerprint().to_string(),
                    digest(&json!(["account-key/v1", account_id, k.to_string()])),
                )
            })
            .collect();
        let snapshot = WalletPolicySnapshot {
            account_id,
            policy_id: policy.clone(),
            network: network.clone(),
            script_type: kind.into(),
            required,
            key_ids: by_fp.into_values().collect(),
        };
        let mut revision = 0;
        if schema(conn)? {
            let record: Option<(i64, String)> = conn
                .query_row(
                    "SELECT id,names_json FROM bitcoin_signer_events
                 WHERE profile_id=? AND wallet_id=? AND policy=? AND kind='names'
                 ORDER BY id DESC LIMIT 1",
                    params![profile, id, policy],
                    |r| Ok((r.get(0)?, r.get(1)?)),
                )
                .optional()
                .map_err(database_error)?;
            if let Some((seq, data)) = record {
                let saved: Names = serde_json::from_str(&data).map_err(|_| stale())?;
                if !saved.keys().eq(names.keys()) {
                    return Err(stale());
                }
                revision = seq;
                names = saved;
            }
        }
        Ok(Self {
            snapshot,
            branches: [receive.selected_descriptor(), change.selected_descriptor()],
            watch_script: match kind {
                "pkh" => Some("P2PKH"),
                "sh" => Some("P2SH"),
                "sh-wpkh" => Some("P2SH-P2WPKH"),
                "sh-wsh" => Some("P2SH-P2WSH"),
                _ => None,
            },
            wallet: id.into(),
            profile,
            network,
            instance,
            policy,
            names,
            required,
            revision,
        })
    }

    fn append(
        &self,
        conn: &Connection,
        kind: &str,
        txid: Option<&str>,
        evidence: Option<&str>,
        names: &Names,
    ) -> Result<()> {
        optional::ensure(conn, BITCOIN_SIGNERS).map_err(|e| AppError::new(e.code, e.message))?;
        conn.execute(
            "INSERT INTO bitcoin_signer_events(
                profile_id,wallet_id,policy,kind,evidence,txid,names_json,recorded_at
             ) VALUES(?,?,?,?,?,?,?,?)
             ON CONFLICT(wallet_id,policy,kind,evidence) DO NOTHING",
            params![
                self.profile,
                self.wallet,
                self.policy,
                kind,
                evidence,
                txid,
                json!(names).to_string(),
                crate::lifecycle::now(conn)?
            ],
        )
        .map_err(database_error)?;
        Ok(())
    }

    fn save(&self, conn: &Connection, values: &Value) -> Result<()> {
        let map = values
            .as_object()
            .filter(|v| v.len() == self.names.len())
            .ok_or_else(invalid_name)?;
        let mut unique = BTreeSet::new();
        let mut names = Names::new();
        for fp in self.names.keys() {
            let label = name(map.get(fp).ok_or_else(invalid_name)?)?;
            if !label.is_empty() && !unique.insert(label.to_lowercase()) {
                return Err(invalid_name());
            }
            names.insert(fp.clone(), label);
        }
        if names != self.names {
            self.append(conn, "names", None, None, &names)?;
        }
        Ok(())
    }

    fn receipt(
        &self,
        conn: &Connection,
        txid: &str,
        witness: Option<&str>,
        signed: &BTreeSet<String>,
    ) -> Result<String> {
        let names: Names = self
            .names
            .iter()
            .filter(|(fp, _)| signed.contains(*fp))
            .map(|(fp, n)| (fp.clone(), n.clone()))
            .collect();
        if names.len() != signed.len() || names.is_empty() {
            return Err(stale());
        }
        let evidence = json!([txid, witness, signed]).to_string();
        self.append(
            conn,
            if witness.is_some() { "witness" } else { "psbt" },
            Some(txid),
            Some(&evidence),
            &names,
        )?;
        Ok(evidence)
    }

    fn page(
        &self,
        conn: &Connection,
        through: i64,
        evidence: Option<&str>,
        txid: Option<&str>,
    ) -> Result<Value> {
        let mut events = vec![];
        let mut next = None;
        if schema(conn)? {
            let filter = if txid.is_some() { " AND txid=?6" } else { "" };
            let columns = transactions::RECEIPT;
            let mut query = conn
                .prepare_cached(&format!(
                    "SELECT {columns},e.id FROM bitcoin_signer_events e
                 WHERE profile_id=?1 AND wallet_id=?2 AND policy=?3 AND kind!='names'
                   AND (?4 IS NULL OR evidence=?4) AND id<=?5{filter}
                 ORDER BY id DESC LIMIT 11",
                ))
                .map_err(database_error)?;
            let mut rows = if let Some(id) = txid {
                query.query(params![
                    self.profile,
                    self.wallet,
                    self.policy,
                    evidence,
                    through,
                    id
                ])
            } else {
                query.query(params![
                    self.profile,
                    self.wallet,
                    self.policy,
                    evidence,
                    through
                ])
            }
            .map_err(database_error)?;
            while let Some(row) = rows.next().map_err(database_error)? {
                if events.len() == 10 {
                    next = Some(row.get::<_, i64>(5).map_err(database_error)?);
                    break;
                }
                events.push(self.read_receipt(row)?);
            }
        }

        Ok(
            json!({"wallet":self.wallet,"policy":self.policy,"revision":self.revision,"required":self.required,"names":self.names,"events":events,"more":next.is_some(),"next":next}),
        )
    }
}

#[cfg(feature = "pro")]
pub(super) fn bind(conn: &Connection, id: &str, review: &mut Value) -> Result<()> {
    let roster = Roster::load(conn, id)?;
    if review["fingerprints"] != json!(roster.names.keys().collect::<Vec<_>>()) {
        return Err(stale());
    }
    review["names"] = json!(roster.names);
    review["name_revision"] = json!(roster.revision);
    review["signer_policy"] = json!(roster.policy);
    Ok(())
}

// The caller has already checked every signature. Re-read the roster under
// the write lock so a concurrent rename cannot be attributed retroactively.
#[cfg(feature = "pro")]
pub(super) fn record(conn: &Connection, review: &Value, txid: &str) -> Result<()> {
    let tx = kassiber_store::write_transaction(conn).map_err(database_error)?;
    record_locked(&tx, review, txid)?;
    tx.commit().map_err(database_error)
}

#[cfg(feature = "pro")]
pub(super) fn record_locked(tx: &Connection, review: &Value, txid: &str) -> Result<()> {
    let roster = Roster::load(tx, review["wallet"].as_str().ok_or_else(stale)?)?;
    if review["signer_policy"] != roster.policy
        || review["name_revision"] != roster.revision
        || review["names"] != json!(roster.names)
    {
        return Err(stale());
    }
    let signed = serde_json::from_value(review["signed_by"].clone()).map_err(|_| stale())?;
    roster.receipt(tx, txid, None, &signed)?;
    Ok(())
}

fn create(conn: &Connection, args: &Value) -> Result<Value> {
    let input = &args["setup"];
    if !input["signers"].is_array() || input.get("wallet").is_some() {
        return Err(invalid());
    }
    // A preview may precede the binding, a stored wallet may not.
    setup::preview(conn, &json!({}))?;
    let preview = setup::preview(conn, input)?;
    if preview["material"] != args["material"] {
        return Err(stale());
    }
    let (receive, change) = preview["material"]
        .as_str()
        .and_then(|v| v.split_once('\n'))
        .ok_or_else(stale)?;
    let mut config = json!({"descriptor":receive,"change_descriptor":change,"chain":"bitcoin","network":preview["network"],"gap_limit":40});
    if let Some(server) = args["backend"].as_str().filter(|s| !s.is_empty()) {
        config["backend"] = json!(server);
    }
    let context = kassiber_setup::context::snapshot(conn)?;
    let created = crate::execute(
        conn,
        crate::Operation::Create {
            workspace_id: py_str(get(&context, "workspace_id").ok_or_else(stale)?),
            profile_id: py_str(get(&context, "profile_id").ok_or_else(stale)?),
            label: args["label"]
                .as_str()
                .map(str::trim)
                .filter(|s| !s.is_empty())
                .ok_or_else(invalid)?
                .into(),
            kind: "descriptor".into(),
            account: None,
            config,
        },
    )?;
    let id = py_str(get(&created, "id").ok_or_else(stale)?);
    let roster = Roster::configuration(conn, &id)?;
    let mut names = json!({});
    for row in preview["signers"].as_array().ok_or_else(stale)? {
        names[row["fingerprint"].as_str().ok_or_else(stale)?] = row["name"].clone();
    }
    roster.save(conn, &names)?;
    // Roll back the account, its signer names and any bookkeeping changes
    // together if the reviewed parent changed or the keys are a duplicate.
    if let Some(parent) = args.get("account_group") {
        return accounts::attach_created(conn, parent, &id);
    }
    Ok(json!({"wallet":id}))
}

#[cfg(feature = "pro")]
pub(super) fn summary(
    conn: &Connection,
    id: &str,
    include_names: bool,
    include_queue: bool,
) -> Result<Value> {
    let roster = Roster::configuration(conn, id)?;
    let mut result = roster.public_summary();
    if roster.watch_script.is_some() {
        // Only the desktop overview may fall back to a public view. Never
        // supply a payment policy, queue, names or peer capability here.
        return if include_queue && !include_names {
            Ok(result)
        } else {
            Err(unsupported())
        };
    }
    if include_names {
        result["names"] = json!(roster.names);
    }
    if include_queue {
        result["policy_id"] = json!(roster.policy);
        result["workspace"] = organize::read(conn, &roster.profile, id)?;
        result["held"] = queue::held(conn, &roster.profile, id)?;
    }
    if include_queue || include_names {
        if let Some(pending) = queue::for_wallet(conn, &roster.profile, id)? {
            result["queued"] = pending;
        }
    }
    Ok(result)
}

#[cfg(feature = "pro")]
pub fn dispatch(conn: &Connection, args: &Value) -> Result<Value> {
    if args["action"] == "checks" {
        return history::update(conn, args, true);
    }
    if args["action"] == "health" {
        return kassiber_setup::networks::read_snapshot(conn, || health::check(conn, args));
    }
    if args["action"] == "inbox" {
        return kassiber_setup::networks::read_snapshot(conn, || queue::inbox(conn, args));
    }
    apply(conn, args)
}

/// Both desktop editions can inspect local on-chain evidence. This route
/// cannot request setup, signing material, queue contents or a payment.
pub fn inspection(conn: &Connection, args: &Value) -> Result<Value> {
    if args["action"] == "checks" {
        return history::update(conn, args, false);
    }
    if args["action"] == "search" {
        return kassiber_setup::networks::read_snapshot(conn, || search::lookup(conn, args));
    }
    if args["action"] == "transaction_hex" {
        return hex::inspect(conn, args, None);
    }
    if matches!(
        args["action"].as_str(),
        Some("transaction" | "verify_transaction")
    ) {
        return transactions::inspect(conn, args, args["action"] == "verify_transaction");
    }
    let id = args["wallet"].as_str().ok_or_else(invalid)?;
    let fields = match args["action"].as_str() {
        Some("list") => &["through", "txid"][..],
        Some("transactions") => &["through"][..],
        Some("statuses") => &["rows"][..],
        Some("rename") => &["names", "revision", "policy"][..],
        Some("verify") => &["txid", "policy"][..],
        Some("summary") => &[][..],
        Some("addresses" | "address_export") => &["address_page"][..],
        _ => return Err(invalid()),
    };
    if args
        .as_object()
        .ok_or_else(invalid)?
        .keys()
        .any(|k| !matches!(k.as_str(), "wallet" | "action") && !fields.contains(&k.as_str()))
    {
        return Err(invalid());
    }
    match args["action"].as_str() {
        Some("statuses") => transactions::statuses(conn, id, args),
        Some("summary") => kassiber_setup::networks::read_snapshot(conn, || {
            Ok(Roster::configuration(conn, id)?.public_summary())
        }),
        Some("addresses" | "address_export") => {
            kassiber_setup::networks::read_snapshot(conn, || {
                let r = Roster::configuration(conn, id)?;
                let wallet = setup::load_synced(
                    conn,
                    &r.profile,
                    id,
                    &r.network,
                    r.instance.as_deref(),
                    true,
                )?
                .0;
                setup::address_page(
                    &wallet,
                    id,
                    &r.network,
                    &args["address_page"],
                    args["action"] == "address_export",
                )
            })
        }
        _ => apply(conn, args),
    }
}
/// Public output only, independent of signer support and sync state. Do
/// not forward parser diagnostics or the original wallet configuration.
fn output_descriptor(conn: &Connection, id: &str) -> Result<Value> {
    let context = kassiber_setup::context::snapshot(conn)?;
    let profile = py_str(get(&context, "profile_id").ok_or_else(stale)?);
    let workspace = py_str(get(&context, "workspace_id").ok_or_else(stale)?);
    let raw: String = conn.query_row(
        "SELECT config_json FROM wallets WHERE id=? AND profile_id=? AND workspace_id=? AND kind='descriptor'",
        params![id, profile, workspace], |row| row.get(0),
    ).optional().map_err(database_error)?.ok_or_else(stale)?;
    let config: Value = serde_json::from_str(&raw).map_err(|_| stale())?;
    network::guard(conn, &profile, &config, None)?;
    match crate::interchange::output_descriptor(&config) {
        Ok(descriptor) => {
            let mut out = json!({"wallet":id,"descriptor":descriptor});
            if let Ok(roster) = Roster::configuration(conn, id) {
                out["account_id"] = json!(roster.snapshot.account_id);
                out["policy_id"] = json!(roster.policy);
                if history::exports(conn, &roster)? {
                    out["record_exports"] = json!(true);
                }
            }
            Ok(out)
        }
        Err(_) => Ok(json!({"wallet":id,"supported":false})),
    }
}

/// Scope is checked by the daemon. This separate allowlist never delegates
/// address display, messages, the payment queue or signing to the Pro handlers.
pub fn configuration(
    conn: &Connection,
    args: &Value,
    backends: &kassiber_setup::backends::Config,
) -> Result<Value> {
    if args["action"]
        .as_str()
        .is_some_and(|action| action.starts_with("group_"))
    {
        return accounts::dispatch(conn, args, backends);
    }
    let keys = args.as_object().ok_or_else(invalid)?;
    let fields: &[&str] = match args["action"].as_str() {
        Some("import_preview") => &["wallet_material", "script_types"],
        Some("accounts") => &["descriptors"],
        Some("output_descriptor") => &["wallet"],
        Some("export") => &["wallet", "policy"],
        Some("create") => &["setup", "label", "backend", "material", "account_group"],
        Some("preview") => &["network", "required", "signers", "script_type"],
        Some("network") => &[],
        _ => return Err(invalid()),
    };
    if keys
        .keys()
        .any(|k| k != "action" && !fields.contains(&k.as_str()))
    {
        return Err(invalid());
    }
    match args["action"].as_str() {
        Some("output_descriptor") => kassiber_setup::networks::read_snapshot(conn, || {
            output_descriptor(conn, args["wallet"].as_str().ok_or_else(invalid)?)
        }),
        Some("accounts") => {
            let list = args["descriptors"].as_array().ok_or_else(invalid)?;
            if args.to_string().len() > 1024 * 1024 {
                return Err(invalid());
            }
            let accounts = crate::interchange::core(list).map_err(|_| unsupported())?;
            Ok(json!({"accounts":accounts}))
        }
        Some("import_preview") => {
            let binding = setup::preview(conn, &json!({}))?;
            crate::preview::import_preview(args, binding["network"].as_str().ok_or_else(invalid)?)
        }
        Some("network") => setup::preview(conn, &json!({})),
        Some("preview") => setup::preview(conn, args),
        _ => apply(conn, args),
    }
}
fn apply(conn: &Connection, args: &Value) -> Result<Value> {
    let action = args["action"].as_str().ok_or_else(invalid)?;
    if matches!(action, "list" | "transactions" | "export") {
        return kassiber_setup::networks::read_snapshot(conn, || {
            let id = args["wallet"].as_str().ok_or_else(invalid)?;
            let roster = Roster::configuration(conn, id)?;
            let through = match args.get("through") {
                None => i64::MAX,
                Some(v) => v.as_i64().filter(|n| *n > 0).ok_or_else(invalid)?,
            };
            match action {
                "export" if args["policy"] == roster.policy => roster.export(),
                "transactions" => roster.transactions(conn, through, None, None),
                "list" => {
                    let id = args
                        .get("txid")
                        .map(|v| {
                            v.as_str()
                                .and_then(|s| s.parse::<bitcoin::Txid>().ok())
                                .map(|id| id.to_string())
                                .ok_or_else(invalid)
                        })
                        .transpose()?;
                    roster.page(conn, through, None, id.as_deref())
                }
                _ => Err(stale()),
            }
        });
    }
    if args.get("through").is_some() {
        return Err(invalid());
    }
    let tx = kassiber_store::write_transaction(conn).map_err(database_error)?;
    let result = if action == "create" {
        create(&tx, args)?
    } else {
        let id = args["wallet"].as_str().ok_or_else(invalid)?;
        let roster = if action == "rename" {
            Roster::configuration(&tx, id)?
        } else {
            Roster::load(&tx, id)?
        };
        match action {
            #[cfg(feature = "pro")]
            "organize" => organize::update(
                &tx,
                &roster.profile,
                id,
                &roster.network,
                roster.instance.as_deref(),
                args,
            )?,
            #[cfg(feature = "pro")]
            "queue" | "resume" | "discard" => {
                queue::dispatch(&tx, &roster.profile, id, action, args)?
            }
            "rename" if args["policy"] == roster.policy && args["revision"] == roster.revision => {
                roster.save(&tx, &args["names"])?;
                Roster::configuration(&tx, id)?.page(&tx, i64::MAX, None, None)?
            }
            "verify" if args["policy"] == roster.policy => {
                let txid = args["txid"]
                    .as_str()
                    .and_then(|s| s.parse::<bitcoin::Txid>().ok())
                    .ok_or_else(invalid)?;
                let evidence = roster.verify(&tx, txid)?;
                roster.page(&tx, i64::MAX, Some(&evidence), None)?
            }
            _ => return Err(stale()),
        }
    };
    tx.commit().map_err(database_error)?;
    Ok(result)
}
