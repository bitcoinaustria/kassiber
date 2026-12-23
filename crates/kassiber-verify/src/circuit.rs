//! Sum eight unsigned cent values (zero padded) and commit to the ordered
//! vector, its context and the opening. Classification stays outside the proof.
use bellman::gadgets::multipack;
#[cfg(any(feature = "prove", test))]
use bellman::{
    gadgets::{
        boolean::{AllocatedBit, Boolean},
        sha256::sha256,
    },
    Circuit, ConstraintSystem, LinearCombination, SynthesisError,
};
use bls12_381::Scalar;
use sha2::{Digest, Sha256};

pub const ROWS: usize = 8;
const SIZE: usize = 32 + 16 + 8 * ROWS;

#[cfg(any(feature = "prove", test))]
pub struct Sum {
    pub opening: Option<[u8; SIZE]>,
    pub total: Option<u64>,
}

pub fn opening(header: &[u8], salt: &[u8; 16], gains: &[u64; ROWS]) -> [u8; SIZE] {
    let mut bytes = [0; SIZE];
    bytes[..32].copy_from_slice(&Sha256::digest(header));
    bytes[32..48].copy_from_slice(salt);
    for (out, gain) in bytes[48..].as_chunks_mut::<8>().0.iter_mut().zip(gains) {
        out.copy_from_slice(&gain.to_be_bytes());
    }
    bytes
}

pub fn inputs(header: &[u8], total: u64, commitment: &[u8]) -> Vec<Scalar> {
    let mut bytes = Sha256::digest(header).to_vec();
    bytes.extend(commitment);
    let mut inputs = vec![Scalar::from(total)];
    inputs.extend(multipack::compute_multipacking::<Scalar>(
        &multipack::bytes_to_bits(&bytes),
    ));
    inputs
}

#[cfg(any(feature = "prove", test))]
impl Circuit<Scalar> for Sum {
    fn synthesize<CS: ConstraintSystem<Scalar>>(self, cs: &mut CS) -> Result<(), SynthesisError> {
        let total = cs.alloc_input(
            || "total cents",
            || {
                self.total
                    .map(Scalar::from)
                    .ok_or(SynthesisError::AssignmentMissing)
            },
        )?;
        let mut sum = LinearCombination::zero();
        let mut bits = Vec::with_capacity(SIZE * 8);
        for i in 0..SIZE {
            for j in (0..8).rev() {
                let bit = AllocatedBit::alloc(
                    cs.namespace(|| format!("byte {i} bit {j}")),
                    self.opening.map(|v| v[i] & (1 << j) != 0),
                )?;
                if i >= 48 {
                    // Eight 64-bit amounts cannot wrap the BLS12-381 scalar field.
                    let shift = (7 - (i - 48) % 8) * 8 + j;
                    sum = sum + (Scalar::from(1u64 << shift), bit.get_variable());
                }
                bits.push(Boolean::from(bit));
            }
        }
        cs.enforce(
            || "sum in cents",
            |_| sum,
            |lc| lc + CS::one(),
            |lc| lc + total,
        );
        let mut public = bits[..256].to_vec();
        public.extend(sha256(cs.namespace(|| "commitment"), &bits)?);
        multipack::pack_into_inputs(cs.namespace(|| "context and commitment"), &public)
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use bellman::gadgets::test::TestConstraintSystem;

    #[test]
    fn exact_sum_and_context() {
        let mut gains = [0; ROWS];
        gains[0] = 123;
        gains[ROWS - 1] = 456;
        let bytes = opening(b"test", &[1; 16], &gains);
        let mut cs = TestConstraintSystem::new();
        Sum {
            opening: Some(bytes),
            total: Some(579),
        }
        .synthesize(&mut cs)
        .unwrap();
        assert!(cs.is_satisfied());
        let hash = Sha256::digest(bytes);
        assert!(cs.verify(&inputs(b"test", 579, &hash)));
        assert!(!cs.verify(&inputs(b"changed", 579, &hash)));
        let mut wrong = TestConstraintSystem::new();
        Sum {
            opening: Some(bytes),
            total: Some(580),
        }
        .synthesize(&mut wrong)
        .unwrap();
        assert!(!wrong.is_satisfied());
    }
}
