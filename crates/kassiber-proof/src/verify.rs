//! The checker. It trusts the program and the tables it is given, and nothing
//! inside a proof.
use std::{path::Path, sync::Arc};

use akita_params::zk::AkitaZkConfig;
use common::jolt_device::JoltDevice;
use jolt_akita_verifier::{
    zk::{
        AkitaZkFinalGroup, AkitaZkOpening, AkitaZkScheduleArtifacts, AkitaZkVerifierSetup,
        CompletionMode,
    },
    AkitaCommitment, AkitaField, AkitaVerifierScheme,
};
use jolt_claims::protocols::jolt::{JoltOneHotConfig, JoltRelationId};
use jolt_crypto::NoVectorCommitment;
use jolt_verifier::{
    stages::{
        formula_dimensions_from_parts,
        zk::akita_zk::{prepare_verifier, verify_akita_zk, AkitaZkJoltProof, GroupPlans},
    },
    JoltVerifierPreprocessing, ProgramPreprocessing, ProofTranscriptConfig,
};

use crate::{decode, program::Loaded, Result};

/// How far the masked opening folds before its zero-knowledge tail. The
/// schedules hold rows for this level only.
pub(crate) const CUT: u32 = 2;

pub(crate) fn opening_config() -> Result<AkitaZkConfig> {
    AkitaZkConfig::new(CUT, 7, 256).map_err(|error| error.to_string())
}

pub(crate) fn trace_group(config: &JoltOneHotConfig) -> AkitaZkFinalGroup {
    match config.committed_chunk_bits() {
        8 => AkitaZkFinalGroup::OneHotK256,
        _ => AkitaZkFinalGroup::OneHotK16,
    }
}

/// The public tables that fix every opening of this proof version. They
/// contain no key and nothing secret.
pub struct Schedules(pub(crate) Arc<AkitaZkScheduleArtifacts>);

impl Schedules {
    pub fn open(directory: &Path) -> Result<Self> {
        AkitaZkScheduleArtifacts::shared_from_directory(
            directory,
            opening_config()?,
            CompletionMode::Direct,
        )
        .map(Self)
        .map_err(|error| error.to_string())
    }

    /// Checks that `loaded` ran to its end on `public` and returned `output`.
    /// The private input stays unknown.
    pub fn check(&self, loaded: &Loaded, public: &[u8], output: &[u8], proof: &[u8]) -> Result<()> {
        let program = ProgramPreprocessing::<AkitaVerifierScheme>::Full(Arc::clone(&loaded.facts));
        let proof: AkitaZkJoltProof<AkitaField, AkitaCommitment> = decode(proof)?;
        let statement = &proof.statement;
        if statement.untrusted_advice_commitment.is_none()
            || !statement.trace_length.is_power_of_two()
        {
            return Err("damaged proof".into());
        }
        let io = JoltDevice {
            inputs: public.to_vec(),
            outputs: output.to_vec(),
            memory_layout: program.memory_layout().clone(),
            ..JoltDevice::default()
        };
        let failed = |_| "the proof is not valid".to_string();
        let config = &statement.config;
        let dimensions = formula_dimensions_from_parts(
            config.one_hot_config,
            statement.trace_length.ilog2() as usize,
            program.bytecode_len(),
            statement.ram_k,
            JoltRelationId::HammingWeightClaimReduction,
        )
        .map_err(failed)?;
        let advice = (true, false);
        let plans =
            GroupPlans::from_shape(config, &dimensions, program.memory_layout(), advice, None)
                .map_err(failed)?;
        let setup = AkitaZkVerifierSetup::from_zk_schedule_artifacts(
            trace_group(&config.one_hot_config),
            Arc::clone(&self.0),
        );
        let shape = setup
            .prepare_shape(&plans.shape())
            .map_err(|_| "this proof has an unknown size".to_string())?;
        let opening = shape
            .witness_metadata(plans.trace.layout_digest())
            .map_err(|error| error.to_string())?;
        let program = JoltVerifierPreprocessing::<_, NoVectorCommitment<AkitaField>>::new(
            program, opening, None,
        )
        .map_err(failed)?;
        let config = ProofTranscriptConfig {
            rw_config: config.rw_config,
            one_hot_config: config.one_hot_config,
            trace_polynomial_order: config.trace_polynomial_order,
        };
        let _ = prepare_verifier(
            &program,
            &setup,
            config,
            statement.trace_length,
            statement.ram_k,
            advice,
        )
        .map_err(failed)?;
        verify_akita_zk::<_, _, AkitaZkOpening>(&program, &setup, &proof, &io, None).map_err(failed)
    }
}
