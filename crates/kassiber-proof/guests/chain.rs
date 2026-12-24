//! Reads Bitcoin transactions and checks that they are in the blockchain.
use alloc::vec::Vec;

use jolt_inlines_sha2::Sha256;

pub struct Reader<'a>(pub &'a [u8]);

impl<'a> Reader<'a> {
    pub fn take(&mut self, n: usize) -> &'a [u8] {
        let (head, tail) = self.0.split_at(n);
        self.0 = tail;
        head
    }
    pub fn hash(&mut self) -> [u8; 32] {
        self.take(32).try_into().unwrap()
    }
    pub fn u8(&mut self) -> u8 {
        self.take(1)[0]
    }
    pub fn u16(&mut self) -> u16 {
        u16::from_le_bytes(self.take(2).try_into().unwrap())
    }
    pub fn u32(&mut self) -> u32 {
        u32::from_le_bytes(self.take(4).try_into().unwrap())
    }
    fn u64(&mut self) -> u64 {
        u64::from_le_bytes(self.take(8).try_into().unwrap())
    }
    /// Bitcoin's variable-length integer, in its shortest form.
    fn compact(&mut self) -> usize {
        match self.u8() {
            0xfd => {
                let n = usize::from(self.u16());
                assert!(n >= 0xfd);
                n
            }
            0xfe => {
                let n = self.u32() as usize;
                assert!(n > 0xffff);
                n
            }
            0xff => panic!("oversized count"),
            n => usize::from(n),
        }
    }
}

pub fn double_sha(data: &[u8]) -> [u8; 32] {
    Sha256::digest(&Sha256::digest(data))
}

/// Walks a Merkle branch from `node` at `position` to its root.
fn root(mut node: [u8; 32], mut position: u32, input: &mut Reader<'_>) -> [u8; 32] {
    let depth = input.u8();
    assert!(depth <= 32);
    let mut pair = [0u8; 64];
    for _ in 0..depth {
        let sibling = input.hash();
        let (left, right) = if position & 1 == 0 {
            (&node, &sibling)
        } else {
            (&sibling, &node)
        };
        pair[..32].copy_from_slice(left);
        pair[32..].copy_from_slice(right);
        node = double_sha(&pair);
        position >>= 1;
    }
    assert_eq!(position, 0);
    node
}

/// Which blocks count. `checkpoint` is the Merkle root over all block hashes
/// up to a height the checker knows. A block above it must carry at least as
/// much work as `target` demands, so inventing one costs a real block.
pub struct Chain {
    pub checkpoint: [u8; 32],
    pub target: [u8; 32],
}

/// A transaction without its witness, split into the parts a proof needs.
pub struct Tx<'a> {
    pub id: [u8; 32],
    pub outpoints: Vec<([u8; 32], u32)>,
    pub outputs: Vec<(u64, &'a [u8])>,
}

impl<'a> Tx<'a> {
    pub fn read(input: &mut Reader<'a>) -> Self {
        let length = input.u32() as usize;
        let raw = input.take(length);
        // A 64-byte transaction could stand in for an inner Merkle node.
        assert_ne!(raw.len(), 64);
        let mut tx = Reader(raw);
        let _version = tx.take(4);
        // Zero inputs would mark witness data, which the transaction id omits.
        let inputs = tx.compact();
        assert!(inputs > 0);
        let mut outpoints = Vec::new();
        for _ in 0..inputs {
            outpoints.push((tx.hash(), tx.u32()));
            let script = tx.compact();
            let _script_and_sequence = tx.take(script + 4);
        }
        let mut outputs = Vec::new();
        for _ in 0..tx.compact() {
            let sats = tx.u64();
            let script = tx.compact();
            outputs.push((sats, tx.take(script)));
        }
        let _locktime = tx.take(4);
        assert!(tx.0.is_empty());
        Self {
            id: double_sha(raw),
            outpoints,
            outputs,
        }
    }

    /// Checks the block this transaction is in and returns the block's time.
    pub fn confirm(&self, chain: &Chain, input: &mut Reader<'_>) -> u32 {
        let position = input.u32();
        let merkle = root(self.id, position, input);
        let header = input.take(80);
        assert!(header[36..68] == merkle);
        let hash = double_sha(header);
        match input.u8() {
            0 => {
                let height = input.u32();
                assert!(
                    root(hash, height, input) == chain.checkpoint,
                    "unknown block"
                );
            }
            1 => assert!(
                hash.iter().rev().le(chain.target.iter().rev()),
                "too little work"
            ),
            _ => panic!("unknown block kind"),
        }
        u32::from_le_bytes(header[68..72].try_into().unwrap())
    }
}

/// The UTC year of a Unix time.
#[allow(dead_code)]
pub fn year(time: u32) -> u32 {
    let mut days = time / 86_400;
    let mut year = 1970;
    loop {
        let length = 365 + u32::from(year % 4 == 0 && (year % 100 != 0 || year % 400 == 0));
        if days < length {
            return year;
        }
        days -= length;
        year += 1;
    }
}
