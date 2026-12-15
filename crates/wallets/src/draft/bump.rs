//! Acceleration is an intent, never a caller-supplied transaction. Both the
//! local options and every signing round resolve the original from the book.
use super::*;
use bitcoin::{Transaction, TxOut, Txid};
use std::collections::{BTreeMap, BTreeSet};
use std::sync::Arc;

mod construct;
mod relay;
pub(super) use relay::{preflight, script_hash};
#[cfg(test)]
mod tests;

fn unavailable() -> AppError {
    AppError::new(
        "bump_unavailable",
        "This unconfirmed transaction cannot be accelerated with the current wallet data.",
    )
}
fn low() -> AppError {
    AppError::new(
        "bump_low",
        "Choose a higher fee to accelerate this transaction.",
    )
}
fn funds() -> AppError {
    AppError::new(
        "bump_funds",
        "The selected output cannot cover the higher fee and a non-dust return to this wallet.",
    )
}

#[derive(Clone, Copy)]
enum Method {
    Options,
    Replace(Option<OutPoint>),
    Cancel,
    Child(u32),
    Spend(u32),
}

pub(super) struct Request {
    row: String,
    txid: Txid,
    method: Method,
}

impl Request {
    pub(super) fn parse(args: &Value) -> Result<Option<Self>> {
        let Some(source) = args.get("fee_bump") else {
            return Ok(None);
        };
        let fields = source.as_object().ok_or_else(invalid)?;
        let outer = args.as_object().ok_or_else(invalid)?;
        let row = source["row"]
            .as_str()
            .filter(|s| !s.is_empty() && s.len() <= 256)
            .ok_or_else(invalid)?;
        let txid = source["txid"]
            .as_str()
            .and_then(|s| s.parse::<Txid>().ok())
            .ok_or_else(invalid)?;
        if source["txid"] != txid.to_string()
            || outer.keys().any(|k| {
                if source["method"] == "spend"
                    && matches!(
                        k.as_str(),
                        "recipient" | "amount_sat" | "send_max" | "subtract_fee_from"
                    )
                {
                    return false;
                }
                !matches!(
                    k.as_str(),
                    "fee_bump"
                        | "wallet"
                        | "sat_vb"
                        | "fee_sat"
                        | "batch_fee_limit_sat"
                        | "review_id"
                )
            })
        {
            return Err(invalid());
        }
        let method = match source.get("method") {
            None if fields.len() == 2 && outer.len() == 1 => Method::Options,
            Some(m) if m == "cancel" && fields.len() == 3 => Method::Cancel,
            Some(m) if m == "rbf" && fields.len() == 3 => Method::Replace(None),
            Some(m) if m == "rbf" && fields.len() == 4 => {
                let point = source["additional"]
                    .as_str()
                    .and_then(|v| v.parse::<OutPoint>().ok())
                    .filter(|p| p.txid != txid && p.to_string() == source["additional"])
                    .ok_or_else(invalid)?;
                Method::Replace(Some(point))
            }
            Some(m) if (m == "cpfp" || m == "spend") && fields.len() == 4 => {
                let vout = source["vout"]
                    .as_u64()
                    .and_then(|n| u32::try_from(n).ok())
                    .ok_or_else(invalid)?;
                if m == "spend" {
                    if outer.contains_key("batch_fee_limit_sat") || !outer.contains_key("recipient")
                    {
                        return Err(invalid());
                    }
                    Method::Spend(vout)
                } else {
                    Method::Child(vout)
                }
            }
            _ => return Err(invalid()),
        };
        Ok(Some(Self {
            row: row.to_owned(),
            txid,
            method,
        }))
    }

    pub(super) fn account(
        &self,
        conn: &Connection,
        profile: &str,
        workspace: &str,
    ) -> Result<String> {
        conn.query_row(
            "SELECT t.wallet_id FROM transactions t JOIN wallets w ON w.id=t.wallet_id
             AND w.profile_id=t.profile_id AND w.workspace_id=t.workspace_id
             WHERE t.id=?1 AND t.profile_id=?2 AND t.workspace_id=?3 AND t.asset='BTC'
             AND t.external_id_kind='txid' AND lower(t.external_id)=?4 AND w.kind='descriptor'
             AND (t.confirmed_at IS NULL OR t.confirmed_at='')",
            params![self.row, profile, workspace, self.txid.to_string()],
            |r| r.get(0),
        )
        .optional()
        .map_err(database_error)?
        .ok_or_else(unavailable)
    }

    pub(super) fn query(&self) -> bool {
        matches!(self.method, Method::Options)
    }
    pub(super) fn coins(&self) -> Vec<OutPoint> {
        match self.method {
            Method::Replace(Some(point)) => vec![point],
            _ => Vec::new(),
        }
    }

    pub(super) fn resolve(
        &self,
        conn: &Connection,
        wallet: &Wallet,
        snapshot: &Snapshot,
        profile: &str,
        id: &str,
        network: &str,
    ) -> Result<Parent> {
        let record = wallet.get_tx(self.txid).ok_or_else(unavailable)?;
        let tx = record.tx_node.tx;
        if record.chain_position.is_confirmed()
            || tx.is_coinbase()
            || tx.input.is_empty()
            || tx.output.is_empty()
            || tx.weight() > Transaction::MAX_STANDARD_WEIGHT
            || tx.compute_txid() != self.txid
        {
            return Err(unavailable());
        }
        let inputs: BTreeSet<_> = tx.input.iter().map(|i| i.previous_output).collect();
        if inputs.len() != tx.input.len() {
            return Err(unavailable());
        }
        let funding: BTreeSet<_> = inputs.iter().map(|p| p.txid).collect();
        let mut confirmed = BTreeSet::new();
        // Only a single unconfirmed parent. An external prevout can be known
        // without its whole transaction. Recheck Electrum height before relay.
        let tip = wallet.latest_checkpoint().block_id();
        for other in wallet.tx_graph().list_canonical_txs(
            wallet.local_chain(),
            tip,
            bdk_chain::CanonicalizationParams::default(),
        ) {
            if funding.contains(&other.tx_node.txid) {
                let ChainPosition::Confirmed { anchor, .. } = other.chain_position else {
                    return Err(unavailable());
                };
                let height = anchor.block_id.height;
                if height > tip.height
                    || (other.tx_node.tx.is_coinbase() && tip.height - height < 99)
                {
                    return Err(unavailable());
                }
                confirmed.insert(other.tx_node.txid);
            }
            if other
                .tx_node
                .tx
                .input
                .iter()
                .any(|i| i.previous_output.txid == self.txid)
            {
                return Err(unavailable());
            }
        }
        let mut owned = 0;
        let mut amounts = Vec::new();
        for input in &tx.input {
            let point = input.previous_output;
            let prev = wallet.tx_graph().get_txout(point).ok_or_else(unavailable)?;
            let mine = wallet.is_mine(prev.script_pubkey.clone());
            if (mine || wallet.tx_graph().get_tx(point.txid).is_some())
                && !confirmed.contains(&point.txid)
            {
                return Err(unavailable());
            }
            if mine {
                if wallet.is_outpoint_locked(point) {
                    return Err(unavailable());
                }
                owned += 1;
            }
            amounts.push(prev.value.to_sat());
        }
        let total = input_total(&amounts)?;
        let paid = input_total(
            &tx.output
                .iter()
                .map(|o| o.value.to_sat())
                .collect::<Vec<_>>(),
        )?;
        let fee = wallet.calculate_fee(&tx).map_err(|_| unavailable())?;
        if total.checked_sub(paid) != Some(fee) || fee > Amount::MAX_MONEY {
            return Err(unavailable());
        }
        if owned > 0 {
            if owned != tx.input.len() || owned > payment::MAX_INPUTS {
                return Err(unavailable());
            }
            let (k, _) = policy(
                &wallet.public_descriptor(KeychainKind::External).to_string(),
                0,
            )?;
            signatures::observed(wallet, self.txid, k).map_err(|_| unavailable())?;
        }
        let outputs = controlled(conn, wallet, snapshot, profile, id, network, self.txid)?;
        let replacement = if owned > 0 {
            Replacement::inspect(wallet, &tx, &outputs, amounts)
        } else {
            None
        };
        if outputs.is_empty() && replacement.is_none() {
            return Err(unavailable());
        }
        Ok(Parent {
            id: self.txid,
            tx,
            fee: fee.to_sat(),
            method: self.method,
            outputs,
            replacement,
        })
    }
}

struct Controlled {
    address: Address,
    change: bool,
    value: Amount,
}

// An unconfirmed output is eligible only here, with agreement between the
// canonical graph and the current Electrum inventory for this exact account.
fn controlled(
    conn: &Connection,
    wallet: &Wallet,
    snapshot: &Snapshot,
    profile: &str,
    id: &str,
    network: &str,
    txid: Txid,
) -> Result<BTreeMap<u32, Controlled>> {
    let mut statement = conn.prepare(
        "SELECT u.vout,u.amount,u.script_pubkey,u.outpoint FROM wallet_utxos u
         JOIN wallet_utxo_refreshes r ON r.wallet_id=u.wallet_id AND r.profile_id=u.profile_id
             AND r.workspace_id=u.workspace_id AND r.backend_name=u.backend_name
             AND r.backend_kind=u.backend_kind AND r.chain=u.chain AND r.network=u.network
             AND r.last_seen_at=u.last_seen_at
         WHERE u.profile_id=?1 AND u.wallet_id=?2 AND u.workspace_id=(SELECT workspace_id FROM profiles WHERE id=?1)
             AND u.backend_name=?3 AND u.chain='bitcoin' AND u.network=?4 AND u.txid=?5
             AND u.asset='BTC' AND u.backend_kind='electrum' AND u.spent_at IS NULL AND u.spent_by IS NULL
             AND u.confirmation_status='mempool' AND u.block_height IS NULL AND u.confirmations=0
             AND u.script_pubkey IS NOT NULL"
    ).map_err(database_error)?;
    let mut rows = statement
        .query(params![
            profile,
            id,
            snapshot.backend,
            network,
            txid.to_string()
        ])
        .map_err(database_error)?;
    let mut inventory = BTreeMap::new();
    while let Some(row) = rows.next().map_err(database_error)? {
        let vout: u32 = row.get(0).map_err(database_error)?;
        let value =
            u64::try_from(row.get::<_, i64>(1).map_err(database_error)?).map_err(|_| stale())?;
        let script: String = row.get(2).map_err(database_error)?;
        let point: String = row.get(3).map_err(database_error)?;
        if point != OutPoint::new(txid, vout).to_string()
            || inventory.insert(vout, (value, script)).is_some()
        {
            return Err(stale());
        }
    }
    let mut outputs = BTreeMap::new();
    for coin in wallet.list_unspent().filter(|c| c.outpoint.txid == txid) {
        let vout = coin.outpoint.vout;
        let Some((value, script)) = inventory.remove(&vout) else {
            continue;
        };
        if coin.chain_position.is_confirmed()
            || coin.txout.value.to_sat().checked_mul(1000) != Some(value)
            || coin.txout.script_pubkey.to_hex_string() != script
        {
            return Err(stale());
        }
        if wallet.is_outpoint_locked(coin.outpoint) {
            continue;
        }
        let address = Address::from_script(&coin.txout.script_pubkey, wallet.network())
            .map_err(|_| stale())?;
        outputs.insert(
            vout,
            Controlled {
                address,
                change: coin.keychain == KeychainKind::Internal,
                value: coin.txout.value,
            },
        );
    }
    Ok(outputs)
}

struct Replacement {
    payees: Vec<(Address, Amount)>,
    change: Option<u32>,
    inputs: Vec<u64>,
}

impl Replacement {
    fn inspect(
        wallet: &Wallet,
        tx: &Transaction,
        outputs: &BTreeMap<u32, Controlled>,
        inputs: Vec<u64>,
    ) -> Option<Self> {
        let seq = tx.input.first()?.sequence;
        if !seq.is_rbf() || tx.input.iter().any(|i| i.sequence != seq) {
            return None;
        }
        let mut change = None;
        let mut payees = Vec::new();
        let mut unique = BTreeSet::new();
        for (i, out) in tx.output.iter().enumerate() {
            let script = out.script_pubkey.clone();
            if !unique.insert(script.clone()) || out.value < script.minimal_non_dust() {
                return None;
            }
            if matches!(
                wallet.derivation_of_spk(script.clone()),
                Some((KeychainKind::Internal, _))
            ) {
                let n = i as u32;
                if tx.output.len() == 1 || change.replace(n).is_some() || !outputs.get(&n)?.change {
                    return None;
                }
            } else {
                let addr = Address::from_script(&script, wallet.network()).ok()?;
                if !addr.is_spend_standard() {
                    return None;
                }
                payees.push((addr, out.value));
            }
        }
        if !(1..=payment::MAX_PAYEES).contains(&payees.len()) {
            return None;
        }
        Some(Self {
            payees,
            change,
            inputs,
        })
    }
}

pub(super) struct Parent {
    id: Txid,
    tx: Arc<Transaction>,
    fee: u64,
    method: Method,
    outputs: BTreeMap<u32, Controlled>,
    replacement: Option<Replacement>,
}

impl Parent {
    pub(super) fn needs_fresh(&self) -> bool {
        !matches!(self.method, Method::Replace(_))
            || self.replacement.as_ref().and_then(|r| r.change).is_none()
    }
    fn size(&self) -> u64 {
        self.tx.vsize() as u64
    }

    pub(super) fn options(
        &self,
        id: &str,
        network: &str,
        source: &Value,
        reservations: &queue::Reservations,
    ) -> Value {
        let txid = self.tx.compute_txid();
        let outputs = self.outputs.iter().map(|(vout,coin)| {
            let mut item=json!({
            "vout":vout,"amount_sat":coin.value.to_sat(),"address":coin.address.to_string(),"change":coin.change
        });
            reservations.annotate(&mut item, std::iter::once(OutPoint::new(txid,*vout)));
            item
        }).collect::<Vec<_>>();
        let mut rbf = self.replacement.as_ref().map(|r|json!({
            "outpoints":self.tx.input.iter().map(|i|i.previous_output.to_string()).collect::<Vec<_>>(),
            "input_values_sat": r.inputs,"recipient_count":r.payees.len(),
            "recipients":r.payees.iter().map(|(a,v)| json!({"recipient":a.to_string(),"amount_sat":v.to_sat()})).collect::<Vec<_>>(),
            "amount_sat":r.payees.iter().map(|(_,a)| a.to_sat()).sum::<u64>(),
            "change_sat":r.change.map(|n|self.tx.output[n as usize].value.to_sat()),
            "can_add": r.inputs.len() < payment::MAX_INPUTS
        }));
        if let Some(option) = &mut rbf {
            reservations.annotate(option, self.tx.input.iter().map(|i| i.previous_output));
        }
        json!({"wallet":id,"network":network,"fee_bump":source,"parent_fee_sat":self.fee,
            "parent_vbytes":self.size(),"rbf":rbf,"outputs":outputs})
    }
}
