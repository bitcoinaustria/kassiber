//! Checks signature coverage and a cutoff for the starting outputs of a
//! payment path. A message signature cannot establish past ownership.
//!
//! The day alone would say nothing: every coin has a history that is old
//! enough, and anyone could present the one of a seller. So each wallet on
//! the path signs a message, and the proof derives every address the coins
//! were paid to from the wallets that signed. [`held`] only reads the book.
use super::*;
use crate::{addresses, message_proof, network};
use bitcoin::secp256k1::Secp256k1;
use kassiber_rates::time;
use kassiber_tax_countries::{lookup, LongTerm, Rules};
use kassiber_verify::{
    chain::{Owners, Wallet},
    proof::{deadline, message, Signed},
};
use miniscript::{Descriptor, DescriptorPublicKey};

/// Asks for the wallets of a path that can sign for it.
pub const SIGNERS: &str = "ui.source_funds.signers";

/// Every wallet signs with its first receive address, the one wallets offer
/// first.
const SIGNER: (u32, u32) = (0, 0);
const DAY: i64 = 86_400;

/// A wallet of the path and the address it signs with.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Signer {
    pub wallet: String,
    pub label: String,
    pub address: String,
    /// The steps to that address, where the wallet's key names its origin.
    pub path: Option<String>,
    pub(super) point: [u8; 64],
    pub(super) code: Hash,
}

/// What the wallets of a path can sign for.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Held {
    /// The day before which every coin was there.
    pub before: String,
    pub signers: Vec<Signer>,
    deposit: Txid,
    scripts: BTreeMap<Vec<u8>, (u8, u32, u32)>,
}

impl Held {
    /// What every wallet signs on the day `on`.
    pub fn message(&self, on: &str) -> Result<String> {
        message(&hex(self.deposit.as_byte_array()), on)
            .map_err(|_| AppError::new("validation", "Give the day of the signature"))
    }

    /// Checks one signature per wallet, by the wallet's id, made on `on`.
    pub fn signed(&self, on: &str, signatures: &BTreeMap<String, String>) -> Result<Holding> {
        let message = self.message(on)?;
        if signatures
            .keys()
            .any(|id| !self.signers.iter().any(|s| &s.wallet == id))
        {
            return Err(unrelated());
        }
        let mut wallets = Vec::new();
        for signer in &self.signers {
            let refused = |code: &str, text: &str| {
                AppError::new(code, format!("{text}: {}", signer.label)).with_details(
                    kassiber_envelope::dict([(
                        "wallet_id",
                        kassiber_envelope::s(signer.wallet.as_str()),
                    )]),
                )
            };
            let text = signatures
                .get(&signer.wallet)
                .ok_or_else(|| refused("proof_signature_missing", "A wallet has not signed yet"))?;
            let signature =
                message_proof::compact(&signer.address, &message, text).ok_or_else(|| {
                    refused(
                        "proof_signature_invalid",
                        "This signature does not fit the address and the message",
                    )
                    .with_hint("Choose the format Standard (Electrum), not BIP322.")
                })?;
            wallets.push(Wallet {
                point: signer.point,
                code: signer.code,
                signer: SIGNER,
                signature,
            });
        }
        Ok(Holding {
            signed: Signed {
                on: on.to_owned(),
                before: Some(self.before.clone()),
            },
            owners: Owners {
                wallets,
                scripts: self.scripts.clone(),
            },
        })
    }
}

pub(super) fn unrelated() -> AppError {
    AppError::new(
        "proof_signature_invalid",
        "A signature does not belong to a key on this payment path",
    )
}

/// A path's wallets with their signatures, ready for the proof.
#[derive(PartialEq, Eq)]
pub struct Holding {
    pub signed: Signed,
    pub(super) owners: Owners,
}

/// The day before which a coin must have come in to be free of tax, or taxed
/// less, when it is sold after a deposit at `deposit`. `None` where the time
/// a coin was held does not matter.
fn cutoff(conn: &Connection, profile: &str, deposit: i64) -> Result<Option<String>> {
    let (country, days): (Option<String>, Option<i64>) = conn
        .query_row(
            "SELECT tax_country,tax_long_term_days FROM profiles WHERE id=?1",
            params![profile],
            |r| Ok((r.get(0)?, r.get(1)?)),
        )
        .map_err(database_error)?;
    let Some(country) = country.and_then(|code| lookup(&code)) else {
        return Ok(None);
    };
    let day = |at: i64| time::epoch(at).map(|text| text[..10].to_owned());
    if country.rules == Rules::Austria {
        return Ok(Some("2021-03-01".into()));
    }
    Ok(match country.long_term {
        LongTerm::Never => None,
        LongTerm::ProfileDays { default } => Some(days.unwrap_or(default))
            .filter(|days| (1..=36_500).contains(days))
            .and_then(|days| day(deposit - days * DAY)),
        LongTerm::MoreThanOneYear => day(deposit).map(|day| {
            let (year, rest) = day.split_at(4);
            let rest = if rest == "-02-29" { "-02-28" } else { rest };
            format!("{:04}{rest}", year.parse::<i32>().unwrap_or(1) - 1)
        }),
    })
}

/// A checked pair of receive and change descriptors. A historical policy
/// may have several keys. The strict holding claim only takes one.
pub(super) struct Account {
    pub signers: Vec<Signer>,
    pub required: u8,
    branches: [Descriptor<DescriptorPublicKey>; 2],
    used: u32,
}

impl Account {
    pub fn matches(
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

pub(super) fn accounts(conn: &Connection, profile: &str, historical: bool) -> Result<Vec<Account>> {
    let Some((network, instance)) = network::binding(conn, profile)? else {
        return Ok(vec![]);
    };
    let chain = bdk_state::network(&network)?;
    let mut statement = conn
        .prepare(
            "SELECT w.id,w.label,w.config_json,
                    (SELECT o.state_json FROM chain_observer_instances o
                     WHERE o.source_wallet_id=w.id AND o.profile_id=w.profile_id
                       AND o.observer_kind='bdk' AND o.state_version=1 AND o.chain='bitcoin' AND o.network=?2
                     ORDER BY o.updated_at DESC LIMIT 1)
             FROM wallets w WHERE w.profile_id=?1 AND w.kind='descriptor' ORDER BY w.id",
        )
        .map_err(database_error)?;
    let rows = statement
        .query_map(params![profile, network], |r| {
            Ok((
                r.get::<_, String>(0)?,
                r.get::<_, String>(1)?,
                r.get::<_, String>(2)?,
                r.get::<_, Option<String>>(3)?,
            ))
        })
        .and_then(Iterator::collect::<std::result::Result<Vec<_>, _>>)
        .map_err(database_error)?;
    let mut found = Vec::new();
    let read = if historical {
        addresses::historical_policy
    } else {
        addresses::policy
    };
    let secp = Secp256k1::verification_only();
    for (wallet, label, config, state) in rows {
        let Ok(policy) = read(conn, profile, &network, instance.as_deref(), &config) else {
            continue;
        };
        let single = matches!(policy.kind, "pkh" | "wpkh" | "sh-wpkh");
        if !(single || historical && matches!(policy.kind, "sh" | "sh-wsh" | "wsh")) {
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
        let signer = |key: &DescriptorPublicKey| {
            let DescriptorPublicKey::XPub(key) = key else {
                return None;
            };
            let steps =
                [SIGNER.0, SIGNER.1].map(|index| bitcoin::bip32::ChildNumber::Normal { index });
            let address = if single {
                branches[0]
                    .at_derivation_index(SIGNER.1)
                    .ok()?
                    .address(chain)
                    .ok()?
            } else {
                // A compact message identifies an individual cosigner. The
                // guest checks the multisig script itself for every coin.
                let child = key.xkey.derive_pub(&secp, &steps).ok()?;
                bitcoin::Address::p2wpkh(&bitcoin::CompressedPublicKey(child.public_key), chain)
            };
            let path = key
                .origin
                .as_ref()
                .map(|(_, path)| format!("m/{}", path.extend(steps)));
            let point = key.xkey.public_key.serialize_uncompressed();
            Some(Signer {
                wallet: wallet.clone(),
                label: label.clone(),
                address: address.to_string(),
                path,
                point: point[1..].try_into().ok()?,
                code: key.xkey.chain_code.to_bytes(),
            })
        };
        let Some(signers) = policy.keys.iter().map(signer).collect::<Option<Vec<_>>>() else {
            continue;
        };
        found.push(Account {
            signers,
            required: policy.required as u8,
            branches,
            used: revealed.unwrap_or(0).saturating_add(policy.gap_limit),
        });
    }
    Ok(found)
}

/// What the wallets of this path can sign for, or `None` when the statement
/// would not hold: a gap, a coin that came later or at an unknown time, a
/// wallet that cannot sign, or a country where the time held does not matter.
pub fn held(conn: &Connection, profile: &str, plan: &Plan) -> Result<Option<Held>> {
    let time = |txid: &Txid| plan.known.get(txid).and_then(|entry| entry.time);
    let Some(before) = time(&plan.deposit)
        .map(|at| cutoff(conn, profile, at.into()))
        .transpose()?
        .flatten()
    else {
        return Ok(None);
    };
    let limit = deadline(&before).map_err(refused)?;
    let mut coins: BTreeSet<Vec<u8>> = BTreeSet::new();
    let mut waiting = vec![plan.deposit];
    let mut seen = BTreeSet::from([plan.deposit]);
    while let Some(txid) = waiting.pop() {
        let entry = &plan.known[&txid];
        let Some(tx) = &entry.raw else {
            return Ok(None);
        };
        check_stored(txid, tx)?;
        let spent = tx.input.iter().map(|input| input.previous_output);
        let own: Vec<_> = spent
            .filter(|coin| entry.paid && plan.known.contains_key(&coin.txid))
            .collect();
        // A pairing with something these coins do not come from is a gap.
        let gap = plan.paired.get(&txid).is_some_and(|before| {
            before
                .iter()
                .any(|from| !own.iter().any(|coin| coin.txid == *from))
        });
        let whole = own.is_empty() || own.len() == tx.input.len();
        let origin = own.is_empty();
        let late = origin && entry.time.is_none_or(|at| at >= limit);
        if seen.len() > LIMIT || gap || !whole || late || (origin && txid == plan.deposit) {
            return Ok(None);
        }
        for coin in own {
            let from = plan.known[&coin.txid].raw.as_ref();
            let Some(output) = from.and_then(|tx| tx.output.get(coin.vout as usize)) else {
                return Ok(None);
            };
            coins.insert(output.script_pubkey.to_bytes());
            if seen.insert(coin.txid) {
                waiting.push(coin.txid);
            }
        }
    }
    let mut signers = Vec::new();
    let mut scripts = BTreeMap::new();
    for mut account in accounts(conn, profile, false)? {
        if scripts.len() == coins.len() {
            break;
        }
        let place = u8::try_from(signers.len()).map_err(|_| mismatch())?;
        if account.matches(&coins, &mut scripts, place)? {
            signers.push(account.signers.pop().ok_or_else(mismatch)?);
        }
    }
    Ok((scripts.len() == coins.len()).then_some(Held {
        before,
        signers,
        deposit: plan.deposit,
        scripts,
    }))
}
