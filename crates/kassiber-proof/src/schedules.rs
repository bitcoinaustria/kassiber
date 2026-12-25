//! Generates the public tables of a proof version. They depend on the sizes
//! of the programs, not on their code, so a new release keeps them unless a
//! program outgrows its size. Changing them starts a new proof version.
use std::{
    fs,
    path::Path,
    sync::{
        atomic::{AtomicUsize, Ordering},
        Arc, Mutex, PoisonError,
    },
    thread,
};

use jolt_akita::zk::{
    generate_zk_schedules, AkitaZkSetup, CompletionMode, ZkScheduleCase, ZkScheduleGroup,
};
use jolt_akita_verifier::AkitaVerifierScheme;
use jolt_claims::protocols::jolt::JoltRelationId;
use jolt_crypto::NoVectorCommitment;
use jolt_verifier::{
    stages::{
        formula_dimensions_from_parts,
        zk::akita_zk::{count_pad_schedule, GroupPlans},
    },
    JoltVerifierPreprocessing, ProgramPreprocessing, ProofTranscriptConfig,
};
use jolt_zk::masking::{DenseSource, MaskedOpeningShape, PrecommittedShape};

use crate::{
    program::Loaded,
    verify::{opening_config, CUT},
    Result,
};

fn case(loaded: &Loaded, steps: u32) -> Result<ZkScheduleCase> {
    let text = |error: &dyn std::fmt::Display| error.to_string();
    let config = loaded.config(steps)?;
    let group = ZkScheduleGroup::OneHotK16;
    let setup =
        AkitaZkSetup::new_on_demand(group.into(), opening_config()?, CompletionMode::Direct)
            .map_err(|error| text(&error))?;
    let facts = &loaded.facts;
    let fields = ProofTranscriptConfig {
        rw_config: config.rw_config,
        one_hot_config: config.one_hot_config,
        trace_polynomial_order: config.trace_polynomial_order,
    };
    let dimensions = formula_dimensions_from_parts(
        config.one_hot_config,
        steps as usize,
        facts.bytecode.code_size,
        config.ram_K,
        JoltRelationId::HammingWeightClaimReduction,
    )
    .map_err(|error| text(&error))?;
    let advice = (true, false);
    let plans = GroupPlans::from_shape(&fields, &dimensions, &facts.memory_layout, advice, None)
        .map_err(|error| text(&error))?;
    let shape = plans.shape();
    let opening = setup.prepare_shape(&shape).map_err(|error| text(&error))?;
    let metadata = opening
        .verifier_shape()
        .witness_metadata(plans.trace.layout_digest())
        .map_err(|error| text(&error))?;
    let verifier = JoltVerifierPreprocessing::<AkitaVerifierScheme, NoVectorCommitment<_>>::new(
        ProgramPreprocessing::Full(Arc::clone(facts)),
        metadata,
        None,
    )
    .map_err(|error| text(&error))?;
    let pads = count_pad_schedule(
        &verifier,
        &plans,
        fields,
        config.trace_length,
        config.ram_K,
        advice,
        opening.verifier_shape(),
    )
    .map_err(|error| text(&error))?;
    Ok(ZkScheduleCase::from_layout(
        group,
        CUT,
        &shape,
        &pads.layout,
    ))
}

/// The generator starts from these tables of the plain mode, which come with
/// the source of the proof system.
const PLAIN: [&str; 4] = [
    "jolt-fp128-onehot-k16.aks",
    "jolt-fp128-onehot-k256.aks",
    "jolt-fp128-dense-bounded.aks",
    "jolt-fp128-dense-full.aks",
];

/// Writes the tables for every size of every given program to `directory`.
/// `plain` is the folder `crates/jolt-akita/schedules` of the proof system.
pub fn generate(directory: &Path, plain: &Path, programs: &[Loaded]) -> Result<()> {
    // The format wants one row of the wide group, which no proof here uses.
    // The smallest one keeps the tables readable on 32-bit checkers.
    let unused = MaskedOpeningShape {
        num_vars: 16,
        num_polys: 20,
        precommitted: vec![PrecommittedShape {
            num_vars: 14,
            source: DenseSource::Bounded,
        }],
    };
    let mut cases = vec![ZkScheduleCase::opening_only(
        ZkScheduleGroup::OneHotK256,
        CUT,
        &unused,
    )];
    let sizes: Vec<(&Loaded, u32)> = programs
        .iter()
        .flat_map(|loaded| {
            let (least, most) = loaded.program.steps;
            (least..=most).map(move |steps| (loaded, steps))
        })
        .collect();
    // Every size is planned on its own core.
    let next = AtomicUsize::new(0);
    let planned = Mutex::new(Vec::new());
    thread::scope(|scope| {
        for _ in 0..thread::available_parallelism()
            .map_or(1, usize::from)
            .min(12)
        {
            let _ = thread::Builder::new()
                .stack_size(128 << 20)
                .spawn_scoped(scope, || {
                    while let Some((loaded, steps)) =
                        sizes.get(next.fetch_add(1, Ordering::Relaxed))
                    {
                        let done = case(loaded, *steps);
                        eprintln!("{} 2^{steps}", loaded.program.name);
                        planned
                            .lock()
                            .unwrap_or_else(PoisonError::into_inner)
                            .push(((loaded.program.name, *steps), done));
                    }
                });
        }
    });
    let mut planned = planned.into_inner().unwrap_or_else(PoisonError::into_inner);
    planned.sort_by_key(|(size, _)| *size);
    if planned.len() != sizes.len() {
        return Err("a size could not be planned".into());
    }
    for (_, done) in planned {
        cases.push(done?);
    }
    if let Some(path) = std::env::var_os("KASSIBER_PROOF_CASES") {
        let text = serde_json::to_vec(&cases).map_err(|error| error.to_string())?;
        fs::write(path, text).map_err(|error| error.to_string())?;
    }
    fs::create_dir_all(directory).map_err(|error| error.to_string())?;
    for name in PLAIN {
        fs::copy(plain.join(name), directory.join(name)).map_err(|error| error.to_string())?;
    }
    generate_zk_schedules(directory, opening_config()?, cases, CompletionMode::Direct)
        .map_err(|error| error.to_string())?;
    for name in PLAIN {
        fs::remove_file(directory.join(name)).map_err(|error| error.to_string())?;
    }
    Ok(())
}
