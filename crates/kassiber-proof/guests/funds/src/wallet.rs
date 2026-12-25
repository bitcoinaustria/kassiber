//! Shows whose coins a path moves. One address of a wallet signed a message,
//! and every coin was paid to an address of that wallet.
//!
//! A wallet is an extended public key. Whoever can sign for one of its
//! addresses and knows that key also has the private keys of all the others:
//! BIP 32 derives them from each other. So one signature covers the wallet,
//! and neither the key nor an address or signature becomes public.
use alloc::vec::Vec;

use jolt_inlines_secp256k1::{
    ecdsa_verify, Secp256k1Fr, Secp256k1Point, Secp256k1PointExt, UnwrapOrSpoilProof,
};
use jolt_inlines_sha2::Sha256;
use ripemd::Ripemd160;
use sha2::{Digest, Sha512};

use super::chain::Reader;

type KeyHash = [u8; 20];

fn limbs(bytes: &[u8]) -> [u64; 4] {
    core::array::from_fn(|i| u64::from_be_bytes(bytes[24 - 8 * i..32 - 8 * i].try_into().unwrap()))
}

fn hash160(data: &[u8]) -> KeyHash {
    Ripemd160::digest(Sha256::digest(data)).into()
}

/// `scalar` times the generator, two bits at a time.
fn times_generator(scalar: &Secp256k1Fr) -> Secp256k1Point {
    let (low, high) = scalar.as_u128_pair();
    let table = [
        Secp256k1Point::generator(),
        Secp256k1Point::generator_times_2_pow_128(),
        Secp256k1Point::generator_times_2_pow_128_plus_1(),
    ];
    let mut sum = Secp256k1Point::infinity();
    for bit in (0..128).rev() {
        let digit = (low >> bit & 1) + 2 * (high >> bit & 1);
        sum = match digit {
            0 => sum.double(),
            digit => sum.double_and_add(&table[digit as usize - 1]),
        };
    }
    sum
}

/// An extended public key: a point and its chain code.
struct Node {
    point: Secp256k1Point,
    code: [u8; 32],
}

impl Node {
    fn compressed(&self) -> [u8; 33] {
        let (x, y) = (self.point.x().e(), self.point.y().e());
        let mut out = [2 + (y[0] & 1) as u8; 33];
        for (i, limb) in x.iter().rev().enumerate() {
            out[1 + 8 * i..9 + 8 * i].copy_from_slice(&limb.to_be_bytes());
        }
        out
    }

    /// BIP 32, without the hardened steps a public key cannot take.
    fn child(&self, index: u32) -> Self {
        assert!(index < 1 << 31, "not a public step");
        let pad = |with: u8| {
            let mut block = [with; 128];
            block.iter_mut().zip(self.code).for_each(|(b, c)| *b ^= c);
            block
        };
        let inner = Sha512::new()
            .chain_update(pad(0x36))
            .chain_update(self.compressed())
            .chain_update(index.to_be_bytes())
            .finalize();
        let tweak = Sha512::new()
            .chain_update(pad(0x5c))
            .chain_update(inner)
            .finalize();
        let scalar = Secp256k1Fr::from_u64_arr(&limbs(&tweak[..32])).unwrap_or_spoil_proof();
        let point = times_generator(&scalar).add(&self.point);
        assert!(!point.is_infinity(), "not a key");
        Self {
            point,
            code: tweak[32..].try_into().unwrap(),
        }
    }
}

/// Whether `script` pays to `key`: P2WPKH, that nested in P2SH, or P2PKH.
fn pays(script: &[u8], key: &KeyHash) -> bool {
    match script {
        [0x00, 0x14, hash @ ..] => hash == key,
        [0x76, 0xa9, 0x14, hash @ .., 0x88, 0xac] => hash == key,
        [0xa9, 0x14, hash @ .., 0x87] => {
            let mut redeem = [0u8; 22];
            redeem[1] = 0x14;
            redeem[2..].copy_from_slice(key);
            *hash == hash160(&redeem)
        }
        _ => false,
    }
}

struct Wallet {
    account: Node,
    /// The steps below the account taken so far, such as change.
    branches: Vec<(u32, Node)>,
    addresses: Vec<((u32, u32), KeyHash)>,
}

impl Wallet {
    fn address(&mut self, branch: u32, index: u32) -> Node {
        let known = self.branches.iter().position(|(step, _)| *step == branch);
        let at = known.unwrap_or_else(|| {
            self.branches.push((branch, self.account.child(branch)));
            self.branches.len() - 1
        });
        self.branches[at].1.child(index)
    }

    fn key(&mut self, branch: u32, index: u32) -> KeyHash {
        let step = (branch, index);
        if let Some((_, key)) = self.addresses.iter().find(|(known, _)| *known == step) {
            return *key;
        }
        let key = hash160(&self.address(branch, index).compressed());
        self.addresses.push((step, key));
        key
    }
}

/// Reads the wallets, each with a signature of one of its addresses on
/// `digest`, and for every script of `coins` which address it pays to.
pub fn check(coins: &[&[u8]], digest: &[u8; 32], input: &mut Reader<'_>) {
    let mut wallets = Vec::new();
    for _ in 0..input.u8() {
        let (x, y) = (limbs(input.take(32)), limbs(input.take(32)));
        let point = Secp256k1Point::from_u64_arr(&[x[0], x[1], x[2], x[3], y[0], y[1], y[2], y[3]])
            .unwrap_or_spoil_proof();
        let code = input.hash();
        assert!(!point.is_infinity(), "not a key");
        let mut wallet = Wallet {
            account: Node { point, code },
            branches: Vec::new(),
            addresses: Vec::new(),
        };
        let signer = wallet.address(input.u32(), input.u32());
        let mut scalar =
            || Secp256k1Fr::from_u64_arr(&limbs(input.take(32))).unwrap_or_spoil_proof();
        let (r, s) = (scalar(), scalar());
        let z = Secp256k1Fr::from_u64_arr(&limbs(digest)).unwrap_or_spoil_proof();
        ecdsa_verify(z, r, s, signer.point).unwrap_or_spoil_proof();
        wallets.push(wallet);
    }
    for script in coins {
        let wallet = usize::from(input.u8());
        let key = wallets[wallet].key(input.u32(), input.u32());
        assert!(pays(script, &key), "a coin of another wallet");
    }
}
