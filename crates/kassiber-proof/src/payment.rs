//! Experimental all-input regtest payment disclosure. The two parties
//! choose their own trusted guest, headers and question. No wallet or I/O.
use std::{num::NonZeroUsize, sync::Arc};

use common::jolt_device::JoltDevice;
use jolt_akita::zk::AkitaZkSetup;
use jolt_akita_verifier::{
    pool::verifier_pool,
    zk::{AkitaZkOpening, AkitaZkVerifierSetup},
    AkitaCommitment, AkitaField, AkitaVerifierScheme,
};
use jolt_claims::protocols::jolt::JoltRelationId;
use jolt_crypto::NoVectorCommitment;
use jolt_prover::{
    akita::{preprocessing::AkitaProverPreprocessing, zk},
    ProverConfig,
};
use jolt_verifier::{
    stages::{
        formula_dimensions_from_parts,
        zk::akita_zk::{
            count_pad_schedule, prepare_verifier, verify_akita_zk, AkitaZkJoltProof, GroupPlans,
        },
    },
    JoltVerifierPreprocessing, ProgramPreprocessing, ProofTranscriptConfig,
};
use jolt_witness::{JoltVmWitnessConfig, JoltVmWitnessInputs, TraceBackend};
use kassiber_verify::{
    chain::{branch, double_sha},
    proof::{hex, message_digest},
};
use rand_core::{OsRng, RngCore};
use sha2::{Digest, Sha256};

use crate::{
    program::Loaded,
    verify::{trace_group, Schedules},
    Result,
};

type Hash = [u8; 32];
const REQUEST: &[u8; 6] = b"KPAY1\x01";
const ANSWER: &[u8; 6] = b"KPAZ1\x01";
const INVALID: &str = "invalid regtest payment question";
const BAD_PROOF: &str = "invalid regtest payment proof";
const LIMIT: usize = 256 * 1024;

/// Sixteen consecutive regtest headers ending at an independently accepted
/// block. Linking headers alone does not establish consensus or chain choice.
pub struct Window {
    first: u32,
    hashes: [Hash; 16],
    root: Hash,
}

impl Window {
    /// The caller must pin the final height and hash separately from any
    /// request or answer. All hashes are in wire order.
    pub fn new(last: u32, expected: Hash, headers: &[[u8; 80]; 16]) -> Result<Self> {
        let hashes = headers.map(|h| double_sha(&h));
        if last % 16 != 15
            || hashes[15] != expected
            || (1..16).any(|i| headers[i][4..36] != hashes[i - 1])
        {
            return Err("unrecognized regtest block window".into());
        }
        let root = branch(hashes.to_vec(), 0)?.1;
        Ok(Self {
            first: last - 15,
            hashes,
            root,
        })
    }

    /// The destination is the invoice's native SegWit v0 public key hash.
    /// Generate a fresh challenge locally. Retain the original for verification.
    pub fn request(&self, destination: [u8; 20], minimum: u64) -> Result<Request> {
        let mut challenge = [0; 16];
        OsRng
            .try_fill_bytes(&mut challenge)
            .map_err(|_| "could not generate a payment challenge")?;
        self.with_challenge(destination, minimum, challenge)
    }

    fn with_challenge(
        &self,
        destination: [u8; 20],
        minimum: u64,
        challenge: [u8; 16],
    ) -> Result<Request> {
        if destination == [0; 20]
            || !(1..=2_100_000_000_000_000).contains(&minimum)
            || challenge == [0; 16]
        {
            return Err(INVALID.into());
        }
        Ok(Request {
            first: self.first,
            root: self.root,
            destination,
            minimum,
            challenge,
        })
    }

    pub fn parse(&self, bytes: &[u8]) -> Result<Request> {
        // Check the entire encoding against this window, including profile,
        // first height and checkpoint. The sender cannot supply a new root.
        let bytes: &[u8; 86] = bytes.try_into().map_err(|_| INVALID)?;
        let request = self.with_challenge(
            bytes[42..62].try_into().unwrap(),
            u64::from_be_bytes(bytes[62..70].try_into().unwrap()),
            bytes[70..].try_into().unwrap(),
        )?;
        if bytes.as_slice() != request.encode() {
            return Err(INVALID.into());
        }
        Ok(request)
    }
}

/// Public facts, never inferred from an incoming answer.
pub struct Request {
    first: u32,
    root: Hash,
    destination: [u8; 20],
    minimum: u64,
    challenge: [u8; 16],
}

impl Request {
    pub fn encode(&self) -> Vec<u8> {
        let mut bytes = REQUEST.to_vec();
        bytes.extend(self.first.to_be_bytes());
        bytes.extend(self.root);
        bytes.extend(self.destination);
        bytes.extend(self.minimum.to_be_bytes());
        bytes.extend(self.challenge);
        bytes
    }

    pub fn preview(&self) -> serde_json::Value {
        serde_json::json!({
            "claim": "payment_and_fresh_signatures_for_all_input_keys",
            "network": "regtest",
            "first_block": self.first, "last_block": self.first + 15,
            "block_root": hex(&self.root), "minimum_sats": self.minimum,
            "destination_script": format!("0014{}",hex(&self.destination)),
            "challenge": hex(&self.challenge),
        })
    }

    /// The signed text is short enough for the one-byte Bitcoin message length.
    pub fn message(&self) -> String {
        format!(
            "Kassiber regtest payment 1 all input keys at least {} sats to 0014{} in blocks {}-{} request {}",
            self.minimum,
            hex(&self.destination),
            self.first,
            self.first + 15,
            hex(&Sha256::digest(self.encode()))
        )
    }

    fn public_input(&self) -> Result<Vec<u8>> {
        postcard::to_stdvec(&(
            self.root,
            self.destination,
            self.minimum,
            message_digest(&self.message()),
        ))
        .map_err(|_| INVALID.into())
    }
}

/// One external wallet's message signature for a distinct P2WPKH script.
#[derive(Clone, Copy)]
pub struct Approval {
    pub public_key_xy: [u8; 64],
    pub signature_rs: [u8; 64],
}

/// Holder-only material. Supply each distinct predecessor transaction once,
/// and each distinct spent script's approval once, in first-use order as
/// the payment inputs are read. All transactions omit SegWit witnesses.
pub struct Evidence<'a> {
    pub payment: &'a [u8],
    pub previous: &'a [&'a [u8]],
    pub approvals: &'a [Approval],
    pub position: u32,
    pub siblings: &'a [Hash],
    pub header: [u8; 80],
}

impl Evidence<'_> {
    fn encode(&self, window: &Window, limit: usize) -> Result<Vec<u8>> {
        let invalid = "invalid private payment evidence";
        if self.position == 0
            || !(1..=20).contains(&self.siblings.len())
            || self.position >> self.siblings.len() != 0
            || !(1..=4).contains(&self.previous.len())
            || !(1..=4).contains(&self.approvals.len())
        {
            return Err(invalid.into());
        }
        let hash = double_sha(&self.header);
        let index = window
            .hashes
            .iter()
            .position(|&h| h == hash)
            .ok_or(invalid)?;
        // Both counts, key/signature pairs, position, depth, Merkle path,
        // header, block index and four block siblings. Bound before copying.
        let fixed =
            2 + 128 * self.approvals.len() + 4 + 1 + 32 * self.siblings.len() + 80 + 4 + 4 * 32;
        let size = std::iter::once(self.payment)
            .chain(self.previous.iter().copied())
            .try_fold(fixed, |total, tx| {
                total.checked_add(4)?.checked_add(tx.len())
            })
            .filter(|&n| n <= limit)
            .ok_or(invalid)?;
        let mut out = Vec::with_capacity(size);
        out.extend((self.payment.len() as u32).to_le_bytes());
        out.extend(self.payment);
        out.push(self.previous.len() as u8);
        for &raw in self.previous {
            out.extend((raw.len() as u32).to_le_bytes());
            out.extend(raw);
        }
        out.push(self.approvals.len() as u8);
        for approval in self.approvals {
            out.extend(approval.public_key_xy);
            out.extend(approval.signature_rs);
        }
        out.extend(self.position.to_le_bytes());
        out.push(self.siblings.len() as u8);
        out.extend(self.siblings.concat());
        out.extend(self.header);
        out.extend((index as u32).to_le_bytes());
        out.extend(branch(window.hashes.to_vec(), index)?.0.concat());
        debug_assert_eq!(out.len(), size);
        Ok(out)
    }
}

type PoolRunner = Box<dyn for<'a> Fn(&'a mut (dyn FnMut() + Send)) + Send + Sync>;

/// Keep Jolt and Akita on the same workers. The closure captures the pool
/// returned by Jolt without requiring a direct dependency on Rayon.
struct Pool(PoolRunner);

impl Pool {
    fn new(threads: usize) -> Option<Self> {
        let threads = NonZeroUsize::new(threads)?;
        let pool = verifier_pool(threads).ok()?;
        Some(Self(Box::new(move |job| pool.install(job))))
    }

    fn install<R: Send>(&self, f: impl FnOnce() -> R + Send) -> R {
        let mut f = Some(f);
        let mut result = None;
        let mut run = || {
            if let Some(f) = f.take() {
                result = Some(f());
            }
        };
        (self.0)(&mut run);
        result.expect("payment worker pool executed closure")
    }
}

fn payment_threads() -> usize {
    if let Ok(raw) = std::env::var("RAYON_NUM_THREADS") {
        if let Ok(n) = raw.parse::<usize>() {
            if n > 0 {
                return n;
            }
        }
    }
    // A heuristic for large machines with two hardware threads per core.
    // available_parallelism reports a limit, not a physical core count.
    let logical = std::thread::available_parallelism().map_or(1, usize::from);
    if logical >= 32 {
        logical / 2
    } else {
        logical
    }
}

/// Caller-selected local program and public tables. Never accept these from
/// the answer. This experiment is unreachable from release program dispatch.
///
/// Cold setup in [`Payment::new`] pre-builds the input-independent prover and
/// verifier preprocessing for the fixed payment proof shape so repeated warm
/// [`Payment::prove`] and [`Payment::verify`] calls reuse it cleanly.
pub struct Payment {
    vm: Loaded,
    config: ProverConfig,
    transcript_config: ProofTranscriptConfig,
    prover_setup: AkitaZkSetup,
    prover_prep: AkitaProverPreprocessing,
    verifier_setup: AkitaZkVerifierSetup,
    verifier_prep: JoltVerifierPreprocessing<AkitaVerifierScheme, NoVectorCommitment<AkitaField>>,
    pool: Option<Pool>,
}

impl Payment {
    pub fn new(trusted_elf: &[u8], tables: Schedules) -> Result<Self> {
        let vm = Loaded::payment(trusted_elf)?;
        let (steps, max_steps) = vm.program.steps;
        if steps != max_steps {
            return Err("payment program must use a fixed step budget".into());
        }
        let config = vm.config(steps)?;
        let transcript_config = ProofTranscriptConfig {
            rw_config: config.rw_config,
            one_hot_config: config.one_hot_config,
            trace_polynomial_order: config.trace_polynomial_order,
        };
        let pool = Pool::new(payment_threads());

        let group = trace_group(&config.one_hot_config);
        let tables_arc = Arc::clone(&tables.0);
        let facts = Arc::clone(&vm.facts);
        let (prover_setup, prover_prep, verifier_setup, verifier_prep) = {
            let setup_fn = || -> Result<_> {
                let prover_setup =
                    AkitaZkSetup::from_zk_schedule_artifacts(group, Arc::clone(&tables_arc));
                let prover_prep = vm.clone().prepare(&prover_setup, &config)?;

                let verifier_setup = AkitaZkVerifierSetup::from_zk_schedule_artifacts(
                    group,
                    Arc::clone(&tables_arc),
                );
                let program = ProgramPreprocessing::<AkitaVerifierScheme>::Full(Arc::clone(&facts));
                let dimensions = formula_dimensions_from_parts(
                    config.one_hot_config,
                    steps as usize,
                    program.bytecode_len(),
                    config.ram_K,
                    JoltRelationId::HammingWeightClaimReduction,
                )
                .map_err(|e| e.to_string())?;
                let advice = (true, false);
                let plans = GroupPlans::from_shape(
                    &transcript_config,
                    &dimensions,
                    program.memory_layout(),
                    advice,
                    None,
                )
                .map_err(|e| e.to_string())?;
                let group_shape = plans.shape();
                let prover_shape = prover_setup
                    .prepare_shape(&group_shape)
                    .map_err(|e| e.to_string())?;
                let verifier_shape = verifier_setup
                    .prepare_shape(&group_shape)
                    .map_err(|e| e.to_string())?;
                let opening = verifier_shape
                    .witness_metadata(plans.trace.layout_digest())
                    .map_err(|e| e.to_string())?;
                let verifier_prep =
                    JoltVerifierPreprocessing::<_, NoVectorCommitment<AkitaField>>::new(
                        program, opening, None,
                    )
                    .map_err(|e| e.to_string())?;
                let pads = count_pad_schedule(
                    &verifier_prep,
                    &plans,
                    transcript_config,
                    config.trace_length,
                    config.ram_K,
                    advice,
                    &verifier_shape,
                )
                .map_err(|e| e.to_string())?;
                prover_shape
                    .prepare_tail_prover(&pads.layout)
                    .map_err(|e| e.to_string())?;
                verifier_shape
                    .prepare_tail(&pads.layout)
                    .map_err(|e| e.to_string())?;
                let _ = prepare_verifier(
                    &verifier_prep,
                    &verifier_setup,
                    transcript_config,
                    config.trace_length,
                    config.ram_K,
                    advice,
                )
                .map_err(|e| e.to_string())?;
                Ok((prover_setup, prover_prep, verifier_setup, verifier_prep))
            };
            match &pool {
                Some(p) => p.install(setup_fn)?,
                None => setup_fn()?,
            }
        };

        Ok(Self {
            vm,
            config,
            transcript_config,
            prover_setup,
            prover_prep,
            verifier_setup,
            verifier_prep,
            pool,
        })
    }

    fn in_pool<R: Send>(&self, f: impl FnOnce() -> R + Send) -> R {
        match &self.pool {
            Some(pool) => pool.install(f),
            None => f(),
        }
    }

    pub fn prove(
        &self,
        window: &Window,
        request: &Request,
        evidence: &Evidence<'_>,
    ) -> Result<Vec<u8>> {
        if request.root != window.root || request.first != window.first {
            return Err(INVALID.into());
        }
        let public = request.public_input()?;
        let private = evidence.encode(window, self.vm.program.private_limit())?;
        let steps = self.vm.program.steps.0;

        self.in_pool(|| {
            let trace = self.vm.run(&public, &private)?;
            if trace.dimensions.trace_length > self.config.trace_length {
                return Err("too much data for one proof".into());
            }
            let io = trace.device.clone();
            let code = self.prover_prep.program_arc().ok_or("missing program")?;
            let witness = TraceBackend::new(
                JoltVmWitnessConfig::new(
                    steps as usize,
                    self.config.ram_K,
                    self.config.one_hot_config,
                )
                .include_untrusted_advice(true),
                JoltVmWitnessInputs::new(&self.vm.code, &code, trace),
            );
            let proof = zk::prove(
                witness,
                &self.prover_prep,
                &self.prover_setup,
                &self.config,
                None,
                &io,
                &mut OsRng,
            )
            .map_err(|error| error.to_string())?;
            let mut answer = ANSWER.to_vec();
            answer.extend(crate::encode(&proof)?);
            self.verify_prepared(&public, &answer)?;
            Ok(answer)
        })
    }

    pub fn verify(&self, original: &Request, answer: &[u8]) -> Result<()> {
        let public = original.public_input()?;
        self.in_pool(|| self.verify_prepared(&public, answer))
    }

    fn verify_prepared(&self, public: &[u8], answer: &[u8]) -> Result<()> {
        let proof = answer
            .strip_prefix(ANSWER)
            .filter(|p| (1..=LIMIT).contains(&p.len()))
            .ok_or(BAD_PROOF)?;
        let proof: AkitaZkJoltProof<AkitaField, AkitaCommitment> =
            crate::decode(proof).map_err(|_| BAD_PROOF)?;
        let statement = &proof.statement;
        if statement.trace_length != self.config.trace_length
            || statement.ram_k != self.config.ram_K
            || statement.config != self.transcript_config
            || statement.untrusted_advice_commitment.is_none()
        {
            return Err(BAD_PROOF.into());
        }
        let io = JoltDevice {
            inputs: public.to_vec(),
            outputs: 1u64.to_le_bytes().to_vec(),
            memory_layout: self.vm.facts.memory_layout.clone(),
            ..JoltDevice::default()
        };
        verify_akita_zk::<_, _, AkitaZkOpening>(
            &self.verifier_prep,
            &self.verifier_setup,
            &proof,
            &io,
            None,
        )
        .map_err(|_| BAD_PROOF.into())
    }
}
