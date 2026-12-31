//! A local review of wallet evidence for a deposit. Nothing here writes a
//! custody decision or decides who owned a wallet. The proof checks the
//! selected path again, including any steps found during explicit export.
use super::*;
use crate::{addresses, network};
use bitcoin::secp256k1::Secp256k1;
use kassiber_verify::chain::{History, HistoryKey, Policy};
use miniscript::{Descriptor, DescriptorPublicKey};

#[derive(PartialEq, Eq)]
pub struct HistoryReview {
    /// Locally visible gaps. A server may supply more evidence during export.
    pub stated: bool,
    pub unknown: bool,
    pub(super) history: History,
}

/// Look only at actual outpoints that lead to this deposit. A stated link
/// lets us inspect the earlier part but never supplies a matching script.
pub fn history(conn: &Connection, profile: &str, plan: &Plan) -> Result<Option<HistoryReview>> {
    let Some(tx) = &plan.known[&plan.deposit].raw else {
        return Ok(None);
    };
    output(tx, plan.amounts)?;
    let mut coins = BTreeSet::new();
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
            coins.insert(output.script_pubkey.to_bytes());
        }
    }

    if coins.is_empty() {
        return Ok(None);
    }
    let mut policies = Vec::new();
    let mut scripts = BTreeMap::new();
    for account in accounts(conn, profile)? {
        if coins.len() == scripts.len() {
            break;
        }
        let place = u8::try_from(policies.len())
            .ok()
            .filter(|n| *n != u8::MAX)
            .ok_or_else(|| refused("Too many policies on this payment path"))?;
        if account.matches(&coins, &mut scripts, place)? {
            policies.push(account.policy);
        }
    }
    unknown |= coins.len() != scripts.len();
    Ok((!policies.is_empty()).then_some(HistoryReview {
        stated,
        unknown,
        history: History { policies, scripts },
    }))
}

/// A checked pair of receive and change descriptors.
struct Account {
    policy: Policy,
    branches: [Descriptor<DescriptorPublicKey>; 2],
    used: u32,
}

impl Account {
    fn matches(
        &self,
        coins: &BTreeSet<Vec<u8>>,
        scripts: &mut BTreeMap<Vec<u8>, (u8, u32, u32)>,
        place: u8,
    ) -> Result<bool> {
        let secp = Secp256k1::verification_only();
        let known = scripts.len();
        for index in 0..=self.used {
            if scripts.len() == coins.len() {
                break;
            }
            for (branch, descriptor) in (0..).zip(&self.branches) {
                let script = descriptor
                    .derived_descriptor(&secp, index)
                    .map_err(|_| mismatch())?
                    .script_pubkey()
                    .to_bytes();
                if coins.contains(&script) {
                    scripts.entry(script).or_insert((place, branch, index));
                }
            }
        }
        Ok(scripts.len() > known)
    }
}

fn accounts(conn: &Connection, profile: &str) -> Result<Vec<Account>> {
    let Some((network, instance)) = network::binding(conn, profile)? else {
        return Ok(vec![]);
    };
    let mut statement = conn
        .prepare(
            "SELECT w.config_json,
                    (SELECT o.state_json FROM chain_observer_instances o
                     WHERE o.source_wallet_id=w.id AND o.profile_id=w.profile_id
                       AND o.observer_kind='bdk' AND o.state_version=1 AND o.chain='bitcoin' AND o.network=?2
                     ORDER BY o.updated_at DESC LIMIT 1)
             FROM wallets w WHERE w.profile_id=?1 AND w.kind='descriptor' ORDER BY w.id",
        )
        .map_err(database_error)?;
    let rows = statement
        .query_map(params![profile, network], |r| {
            Ok((r.get::<_, String>(0)?, r.get::<_, Option<String>>(1)?))
        })
        .and_then(Iterator::collect::<std::result::Result<Vec<_>, _>>)
        .map_err(database_error)?;
    let mut found = Vec::new();
    for (config, state) in rows {
        let Ok(policy) =
            addresses::historical_policy(conn, profile, &network, instance.as_deref(), &config)
        else {
            continue;
        };
        if !matches!(
            policy.kind,
            "pkh" | "wpkh" | "sh-wpkh" | "sh" | "sh-wsh" | "wsh"
        ) {
            continue;
        }
        let state: Value =
            serde_json::from_str(state.as_deref().unwrap_or("{}")).unwrap_or_default();
        let revealed = bdk_state::decode(&state["bdk_changeset"])
            .ok()
            .and_then(|changes| changes.indexer.last_revealed.values().max().copied());
        let (Ok(receive), Ok(change)) = (policy.receive.parse(), policy.change.parse()) else {
            continue;
        };
        let branches: [Descriptor<DescriptorPublicKey>; 2] = [receive, change];
        let account_key = |key: &DescriptorPublicKey| {
            let DescriptorPublicKey::XPub(key) = key else {
                return None;
            };
            let point = key.xkey.public_key.serialize_uncompressed();
            Some(HistoryKey {
                signature: None,
                point: point[1..].try_into().ok()?,
                code: key.xkey.chain_code.to_bytes(),
            })
        };
        let Some(keys) = policy
            .keys
            .iter()
            .map(account_key)
            .collect::<Option<Vec<_>>>()
        else {
            continue;
        };
        found.push(Account {
            policy: Policy {
                keys,
                required: policy.required as u8,
            },
            branches,
            used: revealed.unwrap_or(0).saturating_add(policy.gap_limit),
        });
    }
    Ok(found)
}
