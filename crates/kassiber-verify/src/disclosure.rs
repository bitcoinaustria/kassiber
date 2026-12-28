//! Draft 0 of the minimum disclosure protocol. Synthetic Bitcoin only.
//! No book access, network, signing or acceptance by the report reader.
use crate::{
    proof::{hex, message_digest, varint},
    Result,
};
use sha2::{Digest, Sha256};

// The last byte selects the synthetic holdings experiment. No chain IDs,
// extensible maps, text or embedded programs are accepted from the requester.
const QUESTION: &[u8; 6] = b"KASK0\x01";
const ANSWER: &[u8; 5] = b"KANS0";
const SIZE: usize = QUESTION.len() + 8 + 4 + 32 + 32 + 16;
const LIMIT: usize = 256 * 1024;
const INVALID: &str = "invalid synthetic holdings request";
const BAD_ANSWER: &str = "invalid synthetic holdings answer";

/// One public question. The recipient obtains the expected block and root
/// independently. Parsing bytes alone cannot establish that trust.
#[derive(Clone, Debug, Eq, PartialEq)]
pub struct Request {
    minimum_sats: u64,
    height: u32,
    block: [u8; 32],
    root: [u8; 32],
    challenge: [u8; 16],
}

impl Request {
    /// A caller must supply a fresh random challenge for each new request.
    pub fn new(
        minimum_sats: u64,
        height: u32,
        block: [u8; 32],
        root: [u8; 32],
        challenge: [u8; 16],
    ) -> Result<Self> {
        if !(1..=2_100_000_000_000_000).contains(&minimum_sats)
            || height == 0
            || block == [0; 32]
            || root == [0; 32]
            || challenge == [0; 16]
        {
            return Err(INVALID);
        }
        Ok(Self {
            minimum_sats,
            height,
            block,
            root,
            challenge,
        })
    }

    pub fn encode(&self) -> Vec<u8> {
        let mut bytes = Vec::with_capacity(SIZE);
        bytes.extend(QUESTION);
        bytes.extend(self.minimum_sats.to_be_bytes());
        bytes.extend(self.height.to_be_bytes());
        bytes.extend(self.block);
        bytes.extend(self.root);
        bytes.extend(self.challenge);
        bytes
    }

    pub fn parse(bytes: &[u8]) -> Result<Self> {
        if bytes.len() != SIZE || !bytes.starts_with(QUESTION) {
            return Err(INVALID);
        }
        Self::new(
            u64::from_be_bytes(bytes[6..14].try_into().map_err(|_| INVALID)?),
            u32::from_be_bytes(bytes[14..18].try_into().map_err(|_| INVALID)?),
            bytes[18..50].try_into().map_err(|_| INVALID)?,
            bytes[50..82].try_into().map_err(|_| INVALID)?,
            bytes[82..].try_into().map_err(|_| INVALID)?,
        )
    }

    /// Show every field that would be disclosed before asking for signatures.
    pub fn preview(&self) -> serde_json::Value {
        serde_json::json!({
            "claim": "synthetic_btc_at_least",
            "minimum_sats": self.minimum_sats,
            "height": self.height,
            "block": hex(&self.block),
            "root": hex(&self.root),
            "challenge": hex(&self.challenge),
        })
    }

    /// The external wallet signs this text. The request digest binds all fields.
    pub fn message(&self) -> String {
        format!(
            "Kassiber demo 0 synthetic minimum {} sats block {} request {}",
            self.minimum_sats,
            self.height,
            hex(&Sha256::digest(self.encode()))
        )
    }

    /// Jolt serializes the root, unsigned minimum and Bitcoin message digest.
    pub fn public_input(&self) -> Vec<u8> {
        let mut input = self.root.to_vec();
        varint(&mut input, self.minimum_sats);
        input.extend(message_digest(&self.message()));
        input
    }

    /// Frame one proof for this question. No private inputs or free text.
    pub fn answer(&self, proof: &[u8]) -> Result<Vec<u8>> {
        if !(1..=LIMIT).contains(&proof.len()) {
            return Err(BAD_ANSWER);
        }
        Ok([
            ANSWER.as_slice(),
            &self.encode(),
            &(proof.len() as u32).to_be_bytes(),
            proof,
        ]
        .concat())
    }

    /// Call on the recipient's original question. The callback must verify
    /// with the recipient's own guest and tables. No sender-selected verifier.
    pub fn check(
        &self,
        answer: &[u8],
        verify: impl FnOnce(&[u8], &[u8], &[u8]) -> std::result::Result<(), String>,
    ) -> std::result::Result<(), String> {
        let body = answer.strip_prefix(ANSWER).ok_or(BAD_ANSWER)?;
        let (question, rest) = body.split_at_checked(SIZE).ok_or(BAD_ANSWER)?;
        if question != self.encode() {
            return Err("answer belongs to a different question".into());
        }
        let (size, proof) = rest.split_first_chunk::<4>().ok_or(BAD_ANSWER)?;
        if !(1..=LIMIT).contains(&proof.len()) || u32::from_be_bytes(*size) as usize != proof.len()
        {
            return Err(BAD_ANSWER.into());
        }
        verify(&self.public_input(), &1u64.to_le_bytes(), proof)
    }
}
