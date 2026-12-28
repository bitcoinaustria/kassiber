//! One isolated run per process. Accept no caller-supplied ledger or proof.
#![forbid(unsafe_code)]
mod fixture;
mod gpu;
use kassiber_proof::{program::Loaded, verify::Schedules};
use kassiber_verify::{
    helper,
    proof::{Proof, Statement, PROGRAMS, SIGNATURE},
};
use std::{path::Path, time::Instant};

fn main() {
    let mode = std::env::args()
        .nth(1)
        .expect("cpu, gpu, gpu32, parity or parity32");
    assert!(matches!(
        mode.as_str(),
        "cpu" | "gpu" | "gpu32" | "parity" | "parity32"
    ));
    let force_u32 = mode.ends_with("32");
    let start = Instant::now();
    if mode.starts_with("parity") {
        gpu::parity(force_u32);
        return;
    }
    std::thread::Builder::new()
        .stack_size(128 << 20)
        .spawn(move || {
            let _session = mode.starts_with("gpu").then(|| gpu::start(force_u32));
            assert_eq!(kassiber_proof::describe().unwrap(), PROGRAMS);
            let (private, expected) = fixture::fixture();
            let file = serde_json::to_vec(&expected).unwrap();
            let mut check = kassiber_verify::export::ExportCheck::create(
                false,
                &[0; 16],
                "generic|full-report||",
            )
            .unwrap();
            check.update(&file);
            check.end_file("").unwrap();
            let statement = Statement::Report {
                code: check.finish().unwrap(),
                year: None,
            };
            let public = statement.input().unwrap();
            let elf = kassiber_proof::PROGRAMS[0].1;
            let vm = Loaded::new(statement.program(), elf).unwrap();
            let tables = Schedules::open(Path::new(concat!(
                env!("CARGO_MANIFEST_DIR"),
                "/repo/crates/kassiber-proof/schedules/v1"
            )))
            .unwrap();
            eprintln!("fixture and public setup {:?}", start.elapsed());
            let t = Instant::now();
            let result = vm.prove_once(&tables, &public, &private).unwrap();
            let prove = t.elapsed();
            eprintln!(
                "steps {:?} proof bytes {}",
                result.steps,
                result.proof.len()
            );
            let proof = Proof {
                statement,
                program: elf.to_vec(),
                programs: PROGRAMS.into(),
                signature: SIGNATURE.to_vec(),
                output: result.output,
                proof: result.proof,
            };
            let t = Instant::now();
            proof.matches(&file).unwrap();
            helper::verify(&proof).expect("independent CPU checker");
            let text: String = postcard::from_bytes(&proof.output).unwrap();
            assert_eq!(
                serde_json::from_str::<serde_json::Value>(&text).unwrap(),
                expected
            );
            if mode.starts_with("gpu") {
                gpu::report();
            }
            println!(
                "{mode} proved {prove:?} checked {:?} total {:?}",
                t.elapsed(),
                start.elapsed()
            );
        })
        .unwrap()
        .join()
        .unwrap();
}
