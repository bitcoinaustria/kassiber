//! The prover. It uses the processor only and keeps the private input in
//! memory.
use std::sync::Arc;

use common::constants::RAM_START_ADDRESS;
use jolt_akita::{zk::AkitaZkSetup, AkitaChunkProfile, AkitaField, AkitaScheduleArtifacts};
use jolt_program::{
    execution::{ExecutionBackend, TraceInputs, TraceOutput},
    preprocess::compute_max_ram_k,
};
use jolt_prover::{
    akita::{
        preprocessing::AkitaProverPreprocessing,
        zk::{self, preprocess_full},
    },
    ProverConfig,
};
use jolt_witness::{JoltVmWitnessConfig, JoltVmWitnessInputs, TraceBackend};
use rand_core::OsRng;
use tracer::execution_backend::TracerBackend;

use crate::{
    encode,
    program::Loaded,
    verify::{trace_group, Schedules},
    Result,
};

/// The plain proof mode has tables of its own. The masked mode passes them
/// along without reading them, so they stay empty here.
fn no_plain_tables() -> Result<Arc<AkitaScheduleArtifacts>> {
    AkitaScheduleArtifacts::new(AkitaChunkProfile::default(), vec![], vec![], vec![])
        .map(Arc::new)
        .map_err(|error| error.to_string())
}

pub struct Proved {
    pub output: Vec<u8>,
    pub proof: Vec<u8>,
    /// Steps the program took and the power of two they were padded to.
    pub steps: (usize, usize),
}

impl Loaded {
    /// The shape of a run of `1 << steps` steps. The memory is always counted
    /// as full, so a proof does not show how much of it the run used.
    pub(crate) fn config(&self, steps: u32) -> Result<ProverConfig> {
        let memory =
            compute_max_ram_k(&self.facts.memory_layout).map_err(|error| error.to_string())?;
        ProverConfig::from_padded_dimensions::<AkitaField>(
            1 << steps,
            memory,
            self.facts.max_padded_trace_length,
        )
        .map_err(|error| error.to_string())
    }

    pub(crate) fn prepare(
        self,
        setup: &AkitaZkSetup,
        config: &ProverConfig,
    ) -> Result<AkitaProverPreprocessing> {
        preprocess_full(
            &no_plain_tables()?,
            setup,
            Arc::unwrap_or_clone(self.facts),
            config,
            true,
            false,
        )
        .map_err(|error| error.to_string())
    }

    /// Runs the program without proving it.
    pub fn run(&self, public: &[u8], private: &[u8]) -> Result<TraceOutput> {
        if private.len() > self.program.private_limit() {
            return Err("too much data for one proof".into());
        }
        let private = postcard::to_stdvec(private).map_err(|error| error.to_string())?;
        let memory = self
            .program
            .memory(self.code.program_end - RAM_START_ADDRESS);
        let trace = TracerBackend::new()
            .trace(
                &self.code,
                TraceInputs::new(public.to_vec(), private, vec![], memory),
            )
            .map_err(|_| "the program stopped".to_string())?;
        if trace.device.panic || !trace.dimensions.ends_in_halt {
            return Err("the program refused this input".into());
        }
        Ok(trace)
    }

    pub fn prove(&self, schedules: &Schedules, public: &[u8], private: &[u8]) -> Result<Proved> {
        self.clone().prove_once(schedules, public, private)
    }

    /// The one-shot helper can give the prover its preprocessed bytecode
    /// and RAM image instead of keeping a second copy for later runs.
    pub fn prove_once(
        self,
        schedules: &Schedules,
        public: &[u8],
        private: &[u8],
    ) -> Result<Proved> {
        let trace = self.run(public, private)?;
        let taken = trace.dimensions.trace_length;
        let (least, most) = self.program.steps;
        let steps = taken.next_power_of_two().ilog2().max(least);
        if steps > most {
            return Err("too much data for one proof".into());
        }
        let config = self.config(steps)?;
        let setup = AkitaZkSetup::from_zk_schedule_artifacts(
            trace_group(&config.one_hot_config),
            Arc::clone(&schedules.0),
        );
        let program = Arc::clone(&self.code);
        let prepared = self.prepare(&setup, &config)?;
        let io = trace.device.clone();
        let code = prepared.program_arc().ok_or("missing program")?;
        let witness = TraceBackend::new(
            JoltVmWitnessConfig::new(steps as usize, config.ram_K, config.one_hot_config)
                .include_untrusted_advice(true),
            JoltVmWitnessInputs::new(&program, &code, trace),
        );
        let proof = zk::prove(witness, &prepared, &setup, &config, None, &io, &mut OsRng)
            .map_err(|error| error.to_string())?;
        Ok(Proved {
            output: io.outputs,
            proof: encode(&proof)?,
            steps: (taken, 1 << steps),
        })
    }
}
