//! Lays out Bitcoin transactions as the private input of a proof.
use crate::{proof::WalletEvidence, Result};
use sha2::{Digest, Sha256};
use std::collections::{BTreeMap, BTreeSet};

/// The Merkle roots over every 2,048 block hashes of the main network, from
/// the first block on. `kassiber-proof blocks` rebuilds and checks it.
pub const MAINNET: &[u8] = include_bytes!("../data/mainnet-blocks.bin");
/// Blocks under one listed root.
pub const GROUP: usize = 2048;

type Hash = [u8; 32];
const INVALID: &str = "invalid transaction evidence";

pub fn double_sha(data: &[u8]) -> Hash {
    Sha256::digest(Sha256::digest(data)).into()
}

/// The sibling at every level from leaf `index` up, and the root. An odd
/// level repeats its last node, as in Bitcoin and the Electrum protocol.
pub fn branch(mut level: Vec<Hash>, mut index: usize) -> Result<(Vec<Hash>, Hash)> {
    if index >= level.len() {
        return Err(INVALID);
    }
    let mut siblings = Vec::new();
    while level.len() > 1 {
        if level.len() % 2 == 1 {
            level.extend(level.last().copied());
        }
        siblings.push(level[index ^ 1]);
        index /= 2;
        level = level
            .chunks(2)
            .map(|pair| double_sha(&pair.concat()))
            .collect();
    }
    Ok((siblings, level[0]))
}

/// The nodes of a list such as [`MAINNET`].
pub fn nodes(list: &[u8]) -> Vec<Hash> {
    list.as_chunks::<32>().0.to_vec()
}

/// Where a transaction stands in the blockchain.
pub struct Block {
    pub header: Vec<u8>,
    pub position: u32,
    pub merkle: Vec<Hash>,
    /// Height and branch to the root of the block list. A block above the
    /// list has none and shows its work instead.
    pub listed: Option<(u32, Vec<Hash>)>,
}

impl Block {
    /// `group` holds the hashes of the 2,048 blocks around `height`.
    pub fn list(&mut self, height: u32, group: Vec<Hash>, list: &[u8]) -> Result<()> {
        let index = height as usize;
        if group.len() != GROUP || group[index % GROUP] != double_sha(&self.header) {
            return Err(INVALID);
        }
        let (mut path, root) = branch(group, index % GROUP)?;
        let nodes = nodes(list);
        if nodes.get(index / GROUP) != Some(&root) {
            return Err("the server's blocks differ from the known ones");
        }
        path.extend(branch(nodes, index / GROUP)?.0);
        self.listed = Some((height, path));
        Ok(())
    }

    fn encode(&self, out: &mut Vec<u8>) -> Result<()> {
        if self.header.len() != 80 {
            return Err(INVALID);
        }
        out.extend(self.position.to_le_bytes());
        out.push(self.merkle.len() as u8);
        out.extend(self.merkle.concat());
        out.extend(&self.header);
        match &self.listed {
            Some((height, path)) => {
                out.push(0);
                out.extend(height.to_le_bytes());
                out.push(path.len() as u8);
                out.extend(path.concat());
            }
            None => out.push(1),
        }
        Ok(())
    }
}

/// One transaction of a payment path, serialized without its witness.
pub struct Step {
    pub raw: Vec<u8>,
    /// The holder says the coins came in here.
    pub origin: bool,
    /// Ids of transactions the holder says this one follows, for steps that
    /// are not in the blockchain.
    pub stated: Vec<Hash>,
    pub block: Block,
}

/// A wallet with one key, as an extended public key, and the address of it
/// that signed. All big-endian.
#[derive(PartialEq, Eq)]
pub struct Wallet {
    pub point: [u8; 64],
    pub code: Hash,
    pub signer: (u32, u32),
    pub signature: [u8; 64],
}

/// The wallets that own the coins of a path, and by its script the address
/// each coin was paid to: the wallet's place and the steps below its key.
#[derive(Default, PartialEq, Eq)]
pub struct Owners {
    pub wallets: Vec<Wallet>,
    pub scripts: BTreeMap<Vec<u8>, (u8, u32, u32)>,
}

/// One extended public key of a wallet. A supplied compact signature is
/// always for its first receive key (0/0). This only travels over the pipe.
#[derive(Clone, PartialEq, Eq)]
pub struct HistoryKey {
    pub point: [u8; 64],
    pub code: Hash,
    pub signature: Option<[u8; 64]>,
}

/// One single-key or sorted multisig wallet. The script commits to the
/// threshold and all keys, including keys without a signature.
#[derive(Clone, PartialEq, Eq)]
pub struct Policy {
    pub required: u8,
    pub keys: Vec<HistoryKey>,
}

#[derive(Clone, Default, PartialEq, Eq)]
pub struct History {
    pub policies: Vec<Policy>,
    pub scripts: BTreeMap<Vec<u8>, (u8, u32, u32)>,
}

/// A transaction output: the transaction and its place there.
type Coin = (Hash, u32);

/// The coins `raw` spends and the scripts it pays to, both in order.
fn parts(raw: &[u8]) -> Result<(Vec<Coin>, Vec<&[u8]>)> {
    fn take<'a>(rest: &mut &'a [u8], n: usize) -> Result<&'a [u8]> {
        let (part, tail) = rest.split_at_checked(n).ok_or(INVALID)?;
        *rest = tail;
        Ok(part)
    }
    fn compact(rest: &mut &[u8]) -> Result<usize> {
        let width = match take(rest, 1)?[0] {
            0xfd => 2,
            0xfe => 4,
            0xff => return Err(INVALID),
            n => return Ok(usize::from(n)),
        };
        let mut bytes = [0; 8];
        bytes[..width].copy_from_slice(take(rest, width)?);
        Ok(u64::from_le_bytes(bytes) as usize)
    }
    let mut rest = raw;
    let _version = take(&mut rest, 4)?;
    let mut spent = Vec::new();
    for _ in 0..compact(&mut rest)? {
        let id = take(&mut rest, 32)?.try_into().map_err(|_| INVALID)?;
        let place = take(&mut rest, 4)?.try_into().map_err(|_| INVALID)?;
        spent.push((id, u32::from_le_bytes(place)));
        let script = compact(&mut rest)?;
        let _script = take(&mut rest, script.checked_add(4).ok_or(INVALID)?)?;
    }
    if spent.is_empty() {
        return Err(INVALID);
    }
    let mut paid = Vec::new();
    for _ in 0..compact(&mut rest)? {
        let _amount = take(&mut rest, 8)?;
        let script = compact(&mut rest)?;
        paid.push(take(&mut rest, script)?);
    }
    Ok((spent, paid))
}

struct Path {
    bytes: Vec<u8>,
    // Every linked input in guest order. An endpoint spends a chosen origin
    // or is an input to the deposit. A single input can be both.
    inputs: Vec<(Vec<u8>, bool)>,
    gaps: bool,
}

/// Sort the steps so each follows the ones it spends. The deposit comes last.
fn path(steps: Vec<Step>) -> Result<Path> {
    let deposit = steps
        .last()
        .map(|step| double_sha(&step.raw))
        .ok_or(INVALID)?;
    let mut scripts: BTreeMap<Coin, Vec<u8>> = BTreeMap::new();
    let mut waiting = Vec::new();
    for step in steps {
        let id = double_sha(&step.raw);
        let (spent, paid) = parts(&step.raw)?;
        for (place, script) in (0..).zip(paid) {
            scripts.insert((id, place), script.to_vec());
        }
        waiting.push((id, spent, step));
    }
    let count = u16::try_from(waiting.len()).map_err(|_| "too many transactions")?;
    let mut out = count.to_le_bytes().to_vec();
    let mut order: Vec<Hash> = Vec::new();
    let mut inputs = Vec::new();
    let mut gaps = false;
    let mut origins = BTreeSet::new();
    while !waiting.is_empty() {
        let ready = waiting
            .iter()
            .position(|(id, spent, step)| {
                (*id != deposit || waiting.len() == 1)
                    && !waiting.iter().any(|(other, ..)| {
                        spent.iter().any(|(from, _)| from == other) || step.stated.contains(other)
                    })
            })
            .ok_or("the deposit is not the end of this path")?;
        let (id, spent, step) = waiting.remove(ready);
        out.extend((step.raw.len() as u32).to_le_bytes());
        out.extend(&step.raw);
        out.push(u8::from(step.origin));
        if step.origin {
            origins.insert(id);
        } else {
            gaps |= !step.stated.is_empty();
            for coin in spent {
                let index = order.iter().position(|known| *known == coin.0);
                out.extend(index.map_or(u16::MAX, |i| i as u16).to_le_bytes());
                if index.is_some() {
                    let endpoint = id == deposit || origins.contains(&coin.0);
                    inputs.push((scripts.get(&coin).ok_or(INVALID)?.clone(), endpoint));
                } else {
                    gaps = true;
                }
            }
            out.push(u8::try_from(step.stated.len()).map_err(|_| INVALID)?);
            for from in &step.stated {
                let index = order.iter().position(|known| known == from);
                out.extend((index.ok_or(INVALID)? as u16).to_le_bytes());
            }
        }
        step.block.encode(&mut out)?;
        order.push(id);
    }
    Ok(Path {
        bytes: out,
        inputs,
        gaps,
    })
}

/// With `owners` every linked input must belong to a wallet that signed.
pub fn funds(steps: Vec<Step>, owners: Option<&Owners>) -> Result<Vec<u8>> {
    let Path {
        bytes: mut out,
        inputs,
        ..
    } = path(steps)?;
    if let Some(owners) = owners {
        out.push(u8::try_from(owners.wallets.len()).map_err(|_| "too many wallets")?);
        for wallet in &owners.wallets {
            out.extend(wallet.point);
            out.extend(wallet.code);
            out.extend(wallet.signer.0.to_le_bytes());
            out.extend(wallet.signer.1.to_le_bytes());
            out.extend(wallet.signature);
        }
        for (script, _) in &inputs {
            let (wallet, branch, index) = owners
                .scripts
                .get(script)
                .ok_or("a coin on this path belongs to no wallet that signed")?;
            out.push(*wallet);
            out.extend(branch.to_le_bytes());
            out.extend(index.to_le_bytes());
        }
    }
    Ok(out)
}

/// Prepare the separate wallet-history claim and independently predict the
/// guest's public result. Unknown inputs cannot contribute to a signature.
pub fn continuity(steps: Vec<Step>, history: &History) -> Result<(Vec<u8>, WalletEvidence)> {
    let Path {
        bytes: mut out,
        inputs,
        gaps,
    } = path(steps)?;
    let count = u8::try_from(history.policies.len()).map_err(|_| INVALID)?;
    if count == 0 {
        return Err(INVALID);
    }
    out.push(count);
    for policy in &history.policies {
        let total = u8::try_from(policy.keys.len()).map_err(|_| INVALID)?;
        if !(1..=16).contains(&total) || !(1..=total).contains(&policy.required) {
            return Err(INVALID);
        }
        out.extend([policy.required, total]);
        for key in &policy.keys {
            out.extend(key.point);
            out.extend(key.code);
            out.push(u8::from(key.signature.is_some()));
            if let Some(signature) = key.signature {
                out.extend(signature);
            }
        }
    }
    let mut used = BTreeSet::new();
    let mut evidence = WalletEvidence {
        endpoints_signed: !gaps,
        ..Default::default()
    };
    for (script, endpoint) in inputs {
        let Some(&(place, branch, index)) = history.scripts.get(&script) else {
            evidence.unmatched = true;
            evidence.endpoints_signed = false;
            out.push(u8::MAX);
            continue;
        };
        let policy = history.policies.get(usize::from(place)).ok_or(INVALID)?;
        used.insert(place);
        out.push(place);
        out.extend(branch.to_le_bytes());
        out.extend(index.to_le_bytes());
        let signed = policy
            .keys
            .iter()
            .filter(|key| key.signature.is_some())
            .count();
        if signed >= usize::from(policy.required) {
            evidence.signed = true;
        } else {
            evidence.derived_only |= signed == 0;
            evidence.partial_multisig |= signed != 0;
            evidence.endpoints_signed &= !endpoint;
        }
    }
    if used.len() != history.policies.len() {
        return Err(INVALID);
    }
    Ok((out, evidence))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_block_list_starts_with_the_real_chain() {
        let programs = crate::proof::Programs(crate::proof::PROGRAMS);
        let chain = programs.chain("mainnet").unwrap();
        let (_, root) = branch(nodes(MAINNET), 0).unwrap();
        assert_eq!(chain.root, crate::proof::hex(&root));
        assert_eq!(chain.blocks as usize, MAINNET.len() / 32 * GROUP);
    }

    #[test]
    fn a_branch_leads_from_every_leaf_to_the_root() {
        for count in [1, 2, 3, 7, 8, 13] {
            let leaves: Vec<Hash> = (0..count).map(|n| double_sha(&[n as u8])).collect();
            let root = branch(leaves.clone(), 0).unwrap().1;
            for (index, leaf) in leaves.iter().enumerate() {
                let mut node = *leaf;
                let mut at = index;
                for sibling in branch(leaves.clone(), index).unwrap().0 {
                    let pair = if at.is_multiple_of(2) {
                        [node, sibling]
                    } else {
                        [sibling, node]
                    };
                    node = double_sha(&pair.concat());
                    at /= 2;
                }
                assert_eq!(node, root);
            }
        }
        assert!(branch(vec![[0; 32]], 1).is_err());
    }
}
