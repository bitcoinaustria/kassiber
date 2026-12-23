//! Which keys signed a synced Bitcoin payment, and the names the user gave
//! those keys.
//!
//! A check reads the witness this wallet already stores and verifies every
//! signature against the wallet's own policy. It proves which keys signed the
//! stored transaction, never who held them, when they signed or in what
//! order. Each saved check keeps the names in use at that moment. Nothing
//! here changes the wallet, its balances or any accounting.
use crate::{addresses, database_error, network};
use bdk_wallet::Wallet;
use bitcoin::{
    ecdsa,
    psbt::Input,
    secp256k1::{Message, Secp256k1},
    sighash::{Prevouts, SighashCache},
    taproot, EcdsaSighashType, Psbt, TapSighashType, Transaction, TxOut, Txid, Witness, Wtxid,
};
use kassiber_envelope::{get, py_str, AppError};
use kassiber_store::{
    optional::{self, BITCOIN_SIGNERS},
    rusqlite::{params, Connection, OptionalExtension, Row},
};
use miniscript::psbt::PsbtExt;
use serde_json::{json, Value};
use sha2::{Digest, Sha256};
use std::collections::{BTreeMap, BTreeSet};

type Result<T> = std::result::Result<T, AppError>;
type Names = BTreeMap<String, String>;

pub const PAYMENT: &str = "ui.transactions.signatures";
pub const VERIFY: &str = "ui.transactions.signatures.verify";
pub const SIGNERS: &str = "ui.wallets.signers";
pub const RENAME: &str = "ui.wallets.signers.rename";
pub const KINDS: [&str; 4] = [PAYMENT, VERIFY, SIGNERS, RENAME];
const PAGE: usize = 10;
const NAME_LENGTH: usize = 40;

fn invalid() -> AppError {
    AppError::new("validation", "Invalid signature request")
}
fn stale() -> AppError {
    AppError::new(
        "signature_stale",
        "The wallet, its signers or this payment changed. Reload and try again.",
    )
}
fn refused() -> AppError {
    AppError::new(
        "signature_invalid",
        "The stored transaction could not be verified with this wallet's keys: every input needs standard signatures over the whole transaction",
    )
}
fn sql<T>(result: kassiber_store::rusqlite::Result<T>) -> Result<T> {
    result.map_err(database_error)
}

pub fn execute(conn: &Connection, kind: &str, args: &Value) -> Result<Value> {
    let allowed: &[&str] = match kind {
        PAYMENT => &["row", "through"],
        VERIFY => &["row", "policy"],
        SIGNERS => &["wallet", "through"],
        RENAME => &["wallet", "policy", "revision", "names"],
        _ => return Err(invalid()),
    };
    let fields = args.as_object().ok_or_else(invalid)?;
    if !fields.contains_key("expected_scope")
        || fields
            .keys()
            .any(|k| k != "expected_scope" && !allowed.contains(&k.as_str()))
    {
        return Err(invalid());
    }
    if matches!(kind, PAYMENT | SIGNERS) {
        return kassiber_setup::networks::read_snapshot(conn, || {
            same_book(conn, args)?;
            if kind == PAYMENT {
                payment(conn, args)
            } else {
                signers(conn, args)
            }
        });
    }
    let tx = sql(kassiber_store::write_transaction(conn))?;
    same_book(&tx, args)?;
    let result = if kind == VERIFY {
        verify(&tx, args)?
    } else {
        rename(&tx, args)?
    };
    sql(tx.commit())?;
    Ok(result)
}

/// The caller's book, checked in the snapshot that reads or writes. Another
/// process can switch the active book after the daemon's own check.
fn same_book(conn: &Connection, args: &Value) -> Result<()> {
    let context = kassiber_setup::context::snapshot(conn)?;
    let matches = ["workspace_id", "profile_id"].iter().all(|key| {
        get(&context, key).is_some_and(|id| args["expected_scope"][key] == py_str(id).as_str())
    });
    if matches {
        Ok(())
    } else {
        Err(AppError::new(
            "stale_context",
            "The active book changed before this signature request",
        ))
    }
}

fn text<'a>(args: &'a Value, key: &str) -> Result<&'a str> {
    args[key]
        .as_str()
        .filter(|s| !s.is_empty())
        .ok_or_else(invalid)
}

/// Pages run from the newest entry down; `through` is a returned `next`.
fn through(args: &Value) -> Result<i64> {
    match args.get("through") {
        None => Ok(i64::MAX),
        Some(v) => v.as_i64().filter(|n| *n > 0).ok_or_else(invalid),
    }
}

fn digest(data: &Value) -> String {
    Sha256::digest(data.to_string())
        .iter()
        .map(|b| format!("{b:02x}"))
        .collect()
}

/// A wallet's signing rule and the current name of each key, by master
/// fingerprint. A changed rule or key set starts a new history.
struct Roster {
    wallet: String,
    profile: String,
    workspace: String,
    network: String,
    policy: String,
    required: usize,
    names: Names,
    /// The saved name entry in use, 0 before the first.
    revision: i64,
}

impl Roster {
    /// `None` for wallets this check does not cover: anything but native
    /// SegWit single-key and sorted multisig, or key-path Taproot.
    fn load(conn: &Connection, wallet: &str) -> Result<Option<Roster>> {
        let context = kassiber_setup::context::snapshot(conn)?;
        let profile = py_str(get(&context, "profile_id").ok_or_else(invalid)?);
        let workspace = py_str(get(&context, "workspace_id").ok_or_else(invalid)?);
        let Some((network, instance)) = network::binding(conn, &profile)? else {
            return Ok(None);
        };
        let raw: Option<String> = sql(conn
            .query_row(
                "SELECT config_json FROM wallets
                 WHERE id=?1 AND profile_id=?2 AND workspace_id=?3 AND kind='descriptor'",
                params![wallet, profile, workspace],
                |r| r.get(0),
            )
            .optional())?;
        let Some(raw) = raw else { return Ok(None) };
        let unavailable = addresses::unavailable().code;
        let account = match addresses::policy(conn, &profile, &network, instance.as_deref(), &raw) {
            Ok(account) if matches!(account.kind, "wpkh" | "wsh" | "tr") => account,
            Ok(_) => return Ok(None),
            Err(e) if e.code == unavailable || e.code == "book_network_mismatch" => {
                return Ok(None)
            }
            Err(e) => return Err(e),
        };
        let mut names: Names = account
            .keys
            .iter()
            .map(|k| (k.master_fingerprint().to_string(), String::new()))
            .collect();
        if names.len() != account.keys.len() {
            // Two keys with one fingerprint cannot be told apart.
            return Ok(None);
        }
        let mut material: Vec<_> = account.keys.iter().map(ToString::to_string).collect();
        if account.kind == "tr" {
            material.insert(0, account.kind.to_owned());
        }
        let policy = digest(&json!([network, instance, account.required, material]));
        let mut revision = 0;
        if present(conn)? {
            let saved: Option<(i64, String)> = sql(conn
                .query_row(
                    "SELECT id,names_json FROM bitcoin_signer_events
                     WHERE profile_id=?1 AND wallet_id=?2 AND policy=?3 AND kind='names'
                     ORDER BY id DESC LIMIT 1",
                    params![profile, wallet, policy],
                    |r| Ok((r.get(0)?, r.get(1)?)),
                )
                .optional())?;
            if let Some((id, data)) = saved {
                let saved: Names = serde_json::from_str(&data).map_err(|_| stale())?;
                if !saved.keys().eq(names.keys()) {
                    return Err(stale());
                }
                (revision, names) = (id, saved);
            }
        }
        Ok(Some(Roster {
            wallet: wallet.to_owned(),
            profile,
            workspace,
            network,
            policy,
            required: account.required,
            names,
            revision,
        }))
    }

    fn append(
        &self,
        conn: &Connection,
        kind: &str,
        check: Option<(&str, &str)>,
        names: &Names,
    ) -> Result<()> {
        optional::ensure(conn, BITCOIN_SIGNERS).map_err(|e| AppError::new(e.code, e.message))?;
        sql(conn.execute(
            "INSERT INTO bitcoin_signer_events(
                 profile_id,wallet_id,policy,kind,evidence,txid,names_json,recorded_at)
             VALUES(?1,?2,?3,?4,?5,?6,?7,?8)
             ON CONFLICT(wallet_id,policy,kind,evidence) DO NOTHING",
            params![
                self.profile,
                self.wallet,
                self.policy,
                kind,
                check.map(|c| c.1),
                check.map(|c| c.0),
                json!(names).to_string(),
                crate::lifecycle::now(conn)?
            ],
        ))?;
        Ok(())
    }

    /// One saved check. The row must agree with the evidence it was saved
    /// with; this catches damage, it does not make local history tamper-proof.
    fn receipt(&self, row: &Row<'_>) -> Result<Value> {
        let source: String = sql(row.get("kind"))?;
        let txid: String = sql(row.get("txid"))?;
        let time: String = sql(row.get("recorded_at"))?;
        let names: String = sql(row.get("names_json"))?;
        let evidence: String = sql(row.get("evidence"))?;
        let names: Names = serde_json::from_str(&names).map_err(|_| stale())?;
        let (payment, wtxid, keys): (String, Option<String>, Vec<String>) =
            serde_json::from_str(&evidence).map_err(|_| stale())?;
        let witness = source == "witness";
        if names.is_empty()
            || names.len() > self.required
            || (witness && names.len() != self.required)
            || witness != wtxid.is_some()
            || wtxid
                .as_ref()
                .is_some_and(|id| id.parse::<Wtxid>().is_err())
            || payment != txid
            || !keys.iter().eq(names.keys())
            || !names.keys().all(|fp| self.names.contains_key(fp))
        {
            return Err(stale());
        }
        // The name at the time of the check. A key named only later shows its
        // current name, marked as such.
        let keys: Vec<_> = names
            .iter()
            .map(|(fp, name)| {
                let mut key = json!({"number": self.number(fp), "fingerprint": fp, "name": name});
                if name.is_empty() && !self.names[fp].is_empty() {
                    key["name"] = json!(self.names[fp]);
                    key["named_later"] = json!(true);
                }
                key
            })
            .collect();
        Ok(json!({"source": source, "txid": txid, "wtxid": wtxid, "time": time, "keys": keys}))
    }

    /// A key's place on the wallet's **Signers** card, from 1. Agents tell
    /// unnamed keys apart by it, because they never see a fingerprint.
    fn number(&self, fingerprint: &str) -> Option<usize> {
        self.names
            .keys()
            .position(|key| key == fingerprint)
            .map(|index| index + 1)
    }

    /// `first_save` warns before a write that keeps older builds from opening
    /// the project.
    fn summary(&self, conn: &Connection) -> Result<Value> {
        Ok(
            json!({"supported": true, "wallet": self.wallet, "policy": self.policy,
            "required": self.required, "total": self.names.len(), "first_save": !present(conn)?}),
        )
    }
}

fn present(conn: &Connection) -> Result<bool> {
    optional::present(conn, BITCOIN_SIGNERS).map_err(|e| AppError::new(e.code, e.message))
}

// ---- One payment ---------------------------------------------------------------------------------

/// The wallet and transaction ID of an outgoing on-chain Bitcoin row of the
/// active book. A Lightning payment hash has another `external_id_kind`.
fn outgoing(conn: &Connection, row: &str) -> Result<Option<(String, Txid)>> {
    let context = kassiber_setup::context::snapshot(conn)?;
    let profile = py_str(get(&context, "profile_id").ok_or_else(invalid)?);
    let workspace = py_str(get(&context, "workspace_id").ok_or_else(invalid)?);
    let found: Option<(String, String)> = sql(conn
        .query_row(
            "SELECT wallet_id,external_id FROM transactions
             WHERE id=?1 AND profile_id=?2 AND workspace_id=?3 AND asset='BTC'
               AND direction='outbound' AND external_id_kind='txid'",
            params![row, profile, workspace],
            |r| Ok((r.get(0)?, r.get(1)?)),
        )
        .optional())?;
    Ok(found.and_then(|(wallet, id)| Some((wallet, id.parse().ok()?))))
}

/// The saved checks of one payment, newest first.
fn payment(conn: &Connection, args: &Value) -> Result<Value> {
    let row = text(args, "row")?;
    let through = through(args)?;
    let unsupported = json!({"supported": false, "row": row});
    let Some((wallet, txid)) = outgoing(conn, row)? else {
        return Ok(unsupported);
    };
    let Some(roster) = Roster::load(conn, &wallet)? else {
        return Ok(unsupported);
    };
    checks(conn, &roster, row, txid, through)
}

fn checks(
    conn: &Connection,
    roster: &Roster,
    row: &str,
    txid: Txid,
    through: i64,
) -> Result<Value> {
    let mut out = roster.summary(conn)?;
    out["row"] = json!(row);
    out["txid"] = json!(txid.to_string());
    out["checks"] = json!([]);
    out["count"] = json!(0);
    out["next"] = Value::Null;
    out["versions"] = json!(false);
    out["stored"] = Value::Null;
    out["unchecked"] = json!(true);
    if !present(conn)? {
        return Ok(out);
    }
    let id = txid.to_string();
    let mut query = sql(conn.prepare_cached(
        "SELECT id,kind,txid,names_json,recorded_at,evidence FROM bitcoin_signer_events
         WHERE profile_id=?1 AND wallet_id=?2 AND policy=?3 AND txid=?4
           AND kind IN ('witness','psbt') AND id<=?5
         ORDER BY id DESC LIMIT ?6",
    ))?;
    let mut rows = sql(query.query(params![
        roster.profile,
        roster.wallet,
        roster.policy,
        id,
        through,
        PAGE as i64 + 1
    ]))?;
    let mut page = Vec::new();
    while let Some(row) = sql(rows.next())? {
        if page.len() == PAGE {
            out["next"] = json!(sql(row.get::<_, i64>("id"))?);
            break;
        }
        page.push(roster.receipt(row)?);
    }
    out["checks"] = json!(page);
    // The transaction ID leaves out signatures, so one payment can have been
    // checked with different signer sets. Count them over all pages.
    let (count, sets, witnesses): (i64, i64, i64) = sql(conn.query_row(
        "SELECT COUNT(*), COUNT(DISTINCT CASE WHEN kind='witness' THEN
             (SELECT group_concat(key) FROM (SELECT key FROM json_each(names_json) ORDER BY key)) END),
             COUNT(CASE WHEN kind='witness' THEN 1 END)
         FROM bitcoin_signer_events
         WHERE profile_id=?1 AND wallet_id=?2 AND policy=?3 AND txid=?4
           AND kind IN ('witness','psbt')",
        params![roster.profile, roster.wallet, roster.policy, id],
        |r| Ok((r.get(0)?, r.get(1)?, r.get(2)?)),
    ))?;
    out["count"] = json!(count);
    out["versions"] = json!(sets > 1);
    if witnesses == 0 {
        return Ok(out);
    }
    // A verified signature stays valid, so a checked version needs no second
    // check. Only another version stored since then does.
    let scope = [
        &roster.workspace,
        &roster.profile,
        &roster.wallet,
        &roster.network,
    ];
    let stored = crate::transaction_bytes::historical(conn, scope, txid)
        .ok()
        .flatten()
        .map(|tx| tx.compute_wtxid().to_string());
    let checked: bool = sql(conn.query_row(
        "SELECT ?5 IS NULL OR EXISTS(SELECT 1 FROM bitcoin_signer_events
           WHERE profile_id=?1 AND wallet_id=?2 AND policy=?3 AND txid=?4
             AND kind='witness' AND json_extract(evidence,'$[1]')=?5)",
        params![roster.profile, roster.wallet, roster.policy, id, stored],
        |r| r.get(0),
    ))?;
    out["unchecked"] = json!(!checked);
    out["stored"] = json!(stored);
    Ok(out)
}

fn verify(conn: &Connection, args: &Value) -> Result<Value> {
    let row = text(args, "row")?;
    let (wallet, txid) = outgoing(conn, row)?.ok_or_else(stale)?;
    let roster = Roster::load(conn, &wallet)?.ok_or_else(stale)?;
    if args["policy"] != roster.policy {
        return Err(stale());
    }
    let scope = json!({"profile_id": roster.profile, "workspace_id": roster.workspace});
    let (observer, _, _) = addresses::snapshot(conn, &wallet, &scope).map_err(|e| {
        if e.code == addresses::unavailable().code {
            AppError::new(
                "signature_sync_required",
                "Sync this wallet before checking its signatures",
            )
        } else {
            e
        }
    })?;
    let (wtxid, signed) = observed(&observer, txid, roster.required)?;
    let names: Names = roster
        .names
        .iter()
        .filter(|(fp, _)| signed.contains(*fp))
        .map(|(fp, name)| (fp.clone(), name.clone()))
        .collect();
    if names.len() != signed.len() {
        return Err(stale());
    }
    let id = txid.to_string();
    let wtxid = wtxid.to_string();
    let evidence = json!([id, wtxid, signed]).to_string();
    roster.append(conn, "witness", Some((&id, &evidence)), &names)?;
    checks(conn, &roster, row, txid, i64::MAX)
}

/// The keys that signed the stored transaction. Every previous output and
/// key origin comes from this wallet. A foreign input, a missing witness or
/// any signature that does not cover the whole transaction refuses the check.
fn observed(wallet: &Wallet, txid: Txid, required: usize) -> Result<(Wtxid, BTreeSet<String>)> {
    let tx: Transaction = (*wallet.get_tx(txid).ok_or_else(refused)?.tx_node.tx).clone();
    let mut unsigned = tx.clone();
    let mut wanted = BTreeMap::new();
    for (index, input) in unsigned.input.iter_mut().enumerate() {
        if input.witness.is_empty()
            || !input.script_sig.is_empty()
            || wanted.insert(input.previous_output, index).is_some()
        {
            return Err(refused());
        }
        input.witness.clear();
    }
    let mut psbt = Psbt::from_unsigned_tx(unsigned).map_err(|_| refused())?;
    for output in wallet.list_output() {
        if let Some(index) = wanted.remove(&output.outpoint) {
            psbt.inputs[index] = wallet
                .get_psbt_input(output, None, true)
                .map_err(|_| refused())?;
            if wanted.is_empty() {
                break;
            }
        }
    }
    let previous = psbt
        .inputs
        .iter()
        .map(|input| input.witness_utxo.clone())
        .collect::<Option<Vec<TxOut>>>()
        .filter(|_| wanted.is_empty())
        .ok_or_else(refused)?;
    let mut common: Option<BTreeSet<String>> = None;
    let mut mixed = false;
    for (index, (input, metadata)) in tx.input.iter().zip(&psbt.inputs).enumerate() {
        let signed = if previous[index].script_pubkey.is_p2tr() {
            key_path(&tx, index, &input.witness, metadata, &previous)?
        } else {
            ecdsa_keys(&psbt, index, &input.witness, metadata)?
        };
        if signed.len() != required {
            return Err(refused());
        }
        mixed |= common.as_ref().is_some_and(|first| *first != signed);
        common.get_or_insert(signed);
    }
    // Miniscript runs each script on its witness, in the script's own order.
    for (metadata, input) in psbt.inputs.iter_mut().zip(&tx.input) {
        metadata.final_script_witness = Some(input.witness.clone());
    }
    if psbt
        .extract(&Secp256k1::verification_only())
        .map_err(|_| refused())?
        != tx
    {
        return Err(refused());
    }
    if mixed {
        return Err(AppError::new(
            "signature_mixed_keys",
            "Different keys signed different inputs, so the payment has no single set of signers",
        ));
    }
    Ok((tx.compute_wtxid(), common.ok_or_else(refused)?))
}

/// One SIGHASH_ALL signature per approving key.
fn ecdsa_keys(
    psbt: &Psbt,
    index: usize,
    witness: &Witness,
    metadata: &Input,
) -> Result<BTreeSet<String>> {
    let secp = Secp256k1::verification_only();
    let (message, kind) = psbt
        .sighash_ecdsa(index, &mut SighashCache::new(&psbt.unsigned_tx))
        .map_err(|_| refused())?;
    if kind != EcdsaSighashType::All {
        return Err(refused());
    }
    // Multisig starts with an empty item and ends with its script; a single
    // key ends with the public key.
    let skip = usize::from(metadata.witness_script.is_some());
    let count = witness.len().checked_sub(1 + skip).ok_or_else(refused)?;
    let mut signed = BTreeSet::new();
    for item in witness.iter().skip(skip).take(count) {
        let signature = ecdsa::Signature::from_slice(item).map_err(|_| refused())?;
        let mut keys = metadata.bip32_derivation.iter().filter(|(key, _)| {
            secp.verify_ecdsa(&message, &signature.signature, key)
                .is_ok()
        });
        let (Some((_, (fingerprint, _))), None) = (keys.next(), keys.next()) else {
            return Err(refused());
        };
        if signature.sighash_type != kind || !signed.insert(fingerprint.to_string()) {
            return Err(refused());
        }
    }
    Ok(signed)
}

/// A key-path spend with the default signature hash and no annex.
fn key_path(
    tx: &Transaction,
    index: usize,
    witness: &Witness,
    metadata: &Input,
    previous: &[TxOut],
) -> Result<BTreeSet<String>> {
    let internal = metadata.tap_internal_key.ok_or_else(refused)?;
    let (leaves, (fingerprint, _)) = metadata
        .tap_key_origins
        .get(&internal)
        .ok_or_else(refused)?;
    let signature = witness
        .nth(0)
        .filter(|item| witness.len() == 1 && item.len() == 64)
        .and_then(|item| taproot::Signature::from_slice(item).ok())
        .ok_or_else(refused)?;
    if !leaves.is_empty() || metadata.tap_merkle_root.is_some() {
        return Err(refused());
    }
    let secp = Secp256k1::verification_only();
    let hash = SighashCache::new(tx)
        .taproot_key_spend_signature_hash(index, &Prevouts::All(previous), TapSighashType::Default)
        .map_err(|_| refused())?;
    let output = bitcoin::ScriptBuf::new_p2tr(&secp, internal, None);
    if output != previous[index].script_pubkey {
        return Err(refused());
    }
    let key =
        bitcoin::XOnlyPublicKey::from_slice(&output.as_bytes()[2..]).map_err(|_| refused())?;
    secp.verify_schnorr(&signature.signature, &Message::from(hash), &key)
        .map_err(|_| refused())?;
    Ok(BTreeSet::from([fingerprint.to_string()]))
}

// ---- One wallet ----------------------------------------------------------------------------------

/// A wallet's signing rule, key names and checked payments, each payment at
/// its latest check.
fn signers(conn: &Connection, args: &Value) -> Result<Value> {
    let wallet = text(args, "wallet")?;
    let through = through(args)?;
    let Some(roster) = Roster::load(conn, wallet)? else {
        return Ok(json!({"supported": false, "wallet": wallet}));
    };
    page(conn, &roster, through)
}

fn page(conn: &Connection, roster: &Roster, through: i64) -> Result<Value> {
    let mut out = roster.summary(conn)?;
    out["revision"] = json!(roster.revision);
    out["signers"] = json!(roster
        .names
        .iter()
        .map(|(fp, name)| json!({"number": roster.number(fp), "fingerprint": fp, "name": name}))
        .collect::<Vec<_>>());
    out["payments"] = json!([]);
    out["next"] = Value::Null;
    if !present(conn)? {
        return Ok(out);
    }
    // A payment links to its row only while exactly one active outgoing row
    // of this wallet has its transaction ID.
    let mut query = sql(conn.prepare_cached(
        "WITH latest AS MATERIALIZED (
           SELECT MAX(id) AS id, COUNT(*) AS checks FROM bitcoin_signer_events
           WHERE profile_id=?1 AND wallet_id=?2 AND policy=?3 AND kind IN ('witness','psbt')
             AND txid IS NOT NULL
           GROUP BY txid HAVING MAX(id)<=?4 ORDER BY 1 DESC LIMIT ?5)
         SELECT e.id,e.kind,e.txid,e.names_json,e.recorded_at,e.evidence,latest.checks,
           (SELECT CASE WHEN COUNT(*)=1 THEN MIN(t.id) END FROM transactions t
            WHERE t.wallet_id=?2 AND t.profile_id=?1 AND t.external_id IS NOT NULL
              AND lower(t.external_id)=e.txid AND t.external_id_kind='txid'
              AND t.direction='outbound' AND t.asset='BTC' AND t.excluded=0) AS row_id
         FROM latest JOIN bitcoin_signer_events e ON e.id=latest.id ORDER BY e.id DESC",
    ))?;
    let mut rows = sql(query.query(params![
        roster.profile,
        roster.wallet,
        roster.policy,
        through,
        PAGE as i64 + 1
    ]))?;
    let mut payments = Vec::new();
    while let Some(row) = sql(rows.next())? {
        if payments.len() == PAGE {
            out["next"] = json!(sql(row.get::<_, i64>("id"))?);
            break;
        }
        let mut payment = roster.receipt(row)?;
        payment["count"] = json!(sql(row.get::<_, i64>("checks"))?);
        payment["row"] = json!(sql(row.get::<_, Option<String>>("row_id"))?);
        payments.push(payment);
    }
    out["payments"] = json!(payments);
    Ok(out)
}

fn rename(conn: &Connection, args: &Value) -> Result<Value> {
    let roster = Roster::load(conn, text(args, "wallet")?)?.ok_or_else(stale)?;
    if args["policy"] != roster.policy || args["revision"] != roster.revision {
        return Err(stale());
    }
    let bad = || {
        AppError::new(
            "signer_name",
            "Give each signer a different name of up to 40 characters",
        )
    };
    let given = args["names"]
        .as_object()
        .filter(|m| m.len() == roster.names.len())
        .ok_or_else(bad)?;
    let mut used = BTreeSet::new();
    let mut names = Names::new();
    for fingerprint in roster.names.keys() {
        let name = given
            .get(fingerprint)
            .and_then(Value::as_str)
            .map(str::trim)
            .filter(|n| n.chars().count() <= NAME_LENGTH && !n.chars().any(char::is_control))
            .ok_or_else(bad)?;
        if !name.is_empty() && !used.insert(name.to_lowercase()) {
            return Err(bad());
        }
        names.insert(fingerprint.clone(), name.to_owned());
    }
    if names != roster.names {
        roster.append(conn, "names", None, &names)?;
    }
    let roster = Roster::load(conn, &roster.wallet)?.ok_or_else(stale)?;
    page(conn, &roster, i64::MAX)
}

#[cfg(test)]
mod tests;
