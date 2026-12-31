//! A local review of wallet evidence for a deposit. Nothing here writes a
//! custody decision or decides who owned a wallet. The proof checks the
//! selected path again, including any steps found during explicit export.
use super::*;
use crate::message_proof;
use kassiber_verify::{
    chain::{History, HistoryKey, Policy},
    proof::history_message,
};

/// Keep the strict, all-wallets claim separate from optional evidence.
#[derive(PartialEq, Eq)]
pub enum WalletProof {
    Held(Holding),
    History {
        on: Option<String>,
        history: History,
    },
}

/// One local wallet, possibly with several cosigners. A wallet can occur
/// more than once, including at both ends of a path.
#[derive(PartialEq, Eq)]
pub struct SigningGroup {
    pub required: u8,
    pub keys: Vec<Signer>,
    pub first: bool,
    pub last: bool,
}

impl SigningGroup {
    /// Opaque request keys are local to the book. Never publish them.
    pub fn id(&self, n: usize) -> String {
        let wallet = &self.keys[n].wallet;
        if self.keys.len() == 1 {
            wallet.clone()
        } else {
            format!("{wallet}#{}", n + 1)
        }
    }
}

#[derive(PartialEq, Eq)]
pub struct HistoryReview {
    pub wallets: Vec<SigningGroup>,
    /// Locally visible gaps. A server may supply more evidence during export.
    pub stated: bool,
    pub unknown: bool,
    network: String,
    deposit: Txid,
    vout: u32,
    scripts: BTreeMap<Vec<u8>, (u8, u32, u32)>,
}

impl HistoryReview {
    pub fn message(&self, on: &str) -> Result<String> {
        history_message(
            &self.network,
            &hex(self.deposit.as_byte_array()),
            self.vout,
            on,
        )
        .map_err(|_| {
            AppError::new(
                "validation",
                "Give a valid signature day and Bitcoin network",
            )
        })
    }

    /// An absent key is allowed. Check every supplied entry, including
    /// signatures beyond the quorum. A bad one must never become an omission.
    pub fn check(
        &self,
        on: Option<&str>,
        signatures: &BTreeMap<String, String>,
    ) -> Result<WalletProof> {
        let message = on.map(|day| self.message(day)).transpose()?;
        if message.is_some() == signatures.is_empty() {
            return Err(AppError::new(
                "validation",
                "Give a signature day together with signatures",
            ));
        }
        let mut used = BTreeSet::new();
        let mut policies = Vec::new();
        for wallet in &self.wallets {
            let mut keys = Vec::new();
            for (n, signer) in wallet.keys.iter().enumerate() {
                let id = wallet.id(n);
                let signature = if let Some(text) = signatures.get(&id) {
                    if !used.insert(id.clone()) {
                        return Err(held::unrelated());
                    }
                    let signature = message
                        .as_deref()
                        .and_then(|message| message_proof::compact(&signer.address, message, text));
                    Some(signature.ok_or_else(|| {
                        AppError::new(
                            "proof_signature_invalid",
                            "The signature does not fit the key and wallet history message",
                        )
                        .with_details(kassiber_envelope::dict([(
                            "key_id",
                            kassiber_envelope::s(id),
                        )]))
                        .with_hint(
                            "Use the individual key's Standard (Electrum) message signature.",
                        )
                    })?)
                } else {
                    None
                };
                keys.push(HistoryKey {
                    point: signer.point,
                    code: signer.code,
                    signature,
                });
            }
            policies.push(Policy {
                required: wallet.required,
                keys,
            });
        }
        if used.len() != signatures.len() {
            return Err(held::unrelated());
        }
        Ok(WalletProof::History {
            on: on.map(str::to_owned),
            history: History {
                policies,
                scripts: self.scripts.clone(),
            },
        })
    }
}

/// Look only at actual outpoints that lead to this deposit. A stated link
/// lets us inspect the earlier part but never supplies a matching script.
pub fn history(conn: &Connection, profile: &str, plan: &Plan) -> Result<Option<HistoryReview>> {
    let Some(tx) = &plan.known[&plan.deposit].raw else {
        return Ok(None);
    };
    let (vout, _) = output(tx, plan.amounts)?;
    let mut inputs = Vec::new();
    let mut origins = BTreeSet::new();
    let mut waiting = vec![plan.deposit];
    let mut seen = BTreeSet::from([plan.deposit]);
    let (mut stated, mut unknown) = (false, false);
    while let Some(txid) = waiting.pop() {
        if seen.len() > LIMIT {
            return Ok(None);
        }
        let entry = plan.known.get(&txid).ok_or_else(mismatch)?;
        let Some(tx) = &entry.raw else {
            unknown = true;
            continue;
        };
        check_stored(txid, tx)?;
        let paired = plan
            .paired
            .get(&txid)
            .into_iter()
            .flatten()
            .filter(|from| !tx.input.iter().any(|i| i.previous_output.txid == **from));
        let mut declared = false;
        for &from in paired {
            stated = true;
            declared = true;
            if seen.insert(from) {
                waiting.push(from);
            }
        }
        let spent = tx.input.iter().map(|i| i.previous_output);
        let known: Vec<_> = spent
            .filter(|coin| entry.paid && plan.known.contains_key(&coin.txid))
            .collect();
        if known.is_empty() && !declared {
            origins.insert(txid);
            continue;
        }
        unknown |= !declared && known.len() != tx.input.len();
        for coin in known {
            if seen.insert(coin.txid) {
                waiting.push(coin.txid);
            }
            let Some(from) = &plan.known[&coin.txid].raw else {
                unknown = true;
                continue;
            };
            let output = from.output.get(coin.vout as usize).ok_or_else(mismatch)?;
            inputs.push((output.script_pubkey.to_bytes(), coin.txid, txid));
        }
    }

    let coins = inputs
        .iter()
        .map(|(script, ..)| script.clone())
        .collect::<BTreeSet<_>>();
    if coins.is_empty() {
        return Ok(None);
    }
    let mut wallets = Vec::new();
    let mut scripts = BTreeMap::new();
    for account in held::accounts(conn, profile, true)? {
        if coins.len() == scripts.len() {
            break;
        }
        let place = u8::try_from(wallets.len())
            .ok()
            .filter(|n| *n != u8::MAX)
            .ok_or_else(|| refused("Too many wallets on this payment path"))?;
        if account.matches(&coins, &mut scripts, place)? {
            wallets.push(SigningGroup {
                required: account.required,
                keys: account.signers,
                first: false,
                last: false,
            });
        }
    }
    for (script, source, spending) in inputs {
        if let Some(&(place, ..)) = scripts.get(&script) {
            let wallet = &mut wallets[usize::from(place)];
            wallet.first |= origins.contains(&source);
            wallet.last |= spending == plan.deposit;
        } else {
            unknown = true;
        }
    }
    let network = if plan.network == "main" {
        "mainnet"
    } else {
        &plan.network
    };
    Ok((!wallets.is_empty()).then_some(HistoryReview {
        wallets,
        stated,
        unknown,
        network: network.to_owned(),
        deposit: plan.deposit,
        vout,
        scripts,
    }))
}
