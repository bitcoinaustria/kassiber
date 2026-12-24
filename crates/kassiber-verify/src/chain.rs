//! Lays out Bitcoin transactions as the private input of a proof.
use crate::Result;
use sha2::{Digest, Sha256};

/// The Merkle roots over every 2,048 block hashes of the main network, from
/// the first block on. `dev/kassiber-proof-blocks.py` rebuilds and checks it.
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
    list.chunks_exact(32)
        .map(|node| node.try_into().expect("32 bytes"))
        .collect()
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
    /// Not needed for the deposit itself.
    pub block: Option<Block>,
}

/// The transactions spent by `raw`, in input order.
pub fn spent(raw: &[u8]) -> Result<Vec<Hash>> {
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
    let count = compact(&mut rest)?;
    let mut spent = Vec::new();
    for _ in 0..count {
        spent.push(take(&mut rest, 32)?.try_into().map_err(|_| INVALID)?);
        let _vout = take(&mut rest, 4)?;
        let script = compact(&mut rest)?;
        let _script = take(&mut rest, script.checked_add(4).ok_or(INVALID)?)?;
    }
    if spent.is_empty() {
        return Err(INVALID);
    }
    Ok(spent)
}

/// `steps` in any order that puts the deposit last. Sorts them so that every
/// transaction follows the ones it spends.
pub fn funds(steps: Vec<Step>) -> Result<Vec<u8>> {
    let deposit = steps
        .last()
        .map(|step| double_sha(&step.raw))
        .ok_or(INVALID)?;
    let mut waiting: Vec<_> = steps
        .into_iter()
        .map(|step| Ok((double_sha(&step.raw), spent(&step.raw)?, step)))
        .collect::<Result<_>>()?;
    let count = u16::try_from(waiting.len()).map_err(|_| "too many transactions")?;
    let mut out = count.to_le_bytes().to_vec();
    let mut order: Vec<Hash> = Vec::new();
    while !waiting.is_empty() {
        let ready = waiting
            .iter()
            .position(|(id, spent, step)| {
                (*id != deposit || waiting.len() == 1)
                    && !waiting
                        .iter()
                        .any(|(other, ..)| spent.contains(other) || step.stated.contains(other))
            })
            .ok_or("the deposit is not the end of this path")?;
        let (id, spent, step) = waiting.remove(ready);
        out.extend((step.raw.len() as u32).to_le_bytes());
        out.extend(&step.raw);
        out.push(u8::from(step.origin));
        if !step.origin {
            for from in spent {
                let index = order.iter().position(|known| *known == from);
                out.extend(index.map_or(u16::MAX, |i| i as u16).to_le_bytes());
            }
            out.push(u8::try_from(step.stated.len()).map_err(|_| INVALID)?);
            for from in &step.stated {
                let index = order.iter().position(|known| known == from);
                out.extend((index.ok_or(INVALID)? as u16).to_le_bytes());
            }
        }
        if id != deposit {
            step.block.ok_or(INVALID)?.encode(&mut out)?;
        }
        order.push(id);
    }
    Ok(out)
}

/// One coin and the signature made with its key.
pub struct Coin {
    pub raw: Vec<u8>,
    pub vout: u32,
    pub block: Block,
    /// The uncompressed public key without its prefix byte.
    pub key: [u8; 64],
    pub signature: [u8; 64],
}

pub fn owned(mut coins: Vec<Coin>) -> Result<Vec<u8>> {
    let count = u16::try_from(coins.len()).map_err(|_| "too many coins")?;
    coins.sort_by_key(|coin| (double_sha(&coin.raw), coin.vout));
    let mut out = count.to_le_bytes().to_vec();
    for coin in coins {
        out.extend((coin.raw.len() as u32).to_le_bytes());
        out.extend(&coin.raw);
        coin.block.encode(&mut out)?;
        out.extend(coin.vout.to_le_bytes());
        out.extend(coin.key);
        out.extend(coin.signature);
    }
    Ok(out)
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
