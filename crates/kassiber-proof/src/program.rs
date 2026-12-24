//! The three programs a Kassiber Proof can come from.
use std::sync::Arc;

use common::{
    constants::RAM_START_ADDRESS,
    jolt_device::{MemoryConfig, MemoryLayout},
};
use jolt_program::{execution::JoltProgram, preprocess::JoltProgramPreprocessing};
use jolt_riscv::RV64IMAC_JOLT_ALL_INLINES;
use tracer::TracerInlineExpansionProvider;

use crate::Result;

/// The sizes match the attributes of the guest with the same name and the
/// ones in `guests/build.sh`. They are part of the signed program.
#[derive(Debug)]
pub struct Program {
    pub name: &'static str,
    advice: u64,
    output: u64,
    heap: u64,
    stack: u64,
    /// The smallest and largest run, as powers of two of its steps. A proof
    /// shows which of these sizes the run was padded to.
    pub steps: (u32, u32),
}

pub const REPORT: Program = Program {
    name: "report",
    advice: 1 << 20,
    output: 1 << 15,
    heap: 1 << 25,
    stack: 1 << 20,
    steps: (20, 26),
};
pub const FUNDS: Program = Program {
    name: "funds",
    advice: 1 << 18,
    output: 1 << 12,
    heap: 1 << 20,
    stack: 1 << 16,
    steps: (18, 24),
};
pub const OWNED: Program = Program {
    name: "owned",
    ..FUNDS
};
pub const ALL: [&Program; 3] = [&REPORT, &FUNDS, &OWNED];

impl Program {
    /// Bytes of private input that fit, after their length prefix.
    pub fn private_limit(&self) -> usize {
        self.advice as usize - 5
    }

    pub(crate) fn memory(&self, program_size: u64) -> MemoryConfig {
        MemoryConfig {
            max_input_size: 4096,
            max_trusted_advice_size: 4096,
            max_untrusted_advice_size: self.advice,
            max_output_size: self.output,
            stack_size: self.stack,
            heap_size: self.heap,
            program_size: Some(program_size),
        }
    }
}

/// One of the programs with its code, as both sides of a proof see it.
pub struct Loaded {
    pub program: &'static Program,
    #[cfg(feature = "prove")]
    pub(crate) code: Arc<JoltProgram>,
    pub(crate) facts: Arc<JoltProgramPreprocessing>,
}

impl Loaded {
    pub fn new(name: &str, elf: &[u8]) -> Result<Self> {
        let program = ALL
            .into_iter()
            .find(|program| program.name == name)
            .ok_or("unknown program")?;
        // Both crates register instructions for hashes and signatures when
        // they are linked. Without a use of their code the linker drops them.
        std::hint::black_box((
            jolt_inlines_sha2::store_inlines as fn() -> _,
            jolt_inlines_secp256k1::store_inlines as fn() -> _,
        ));
        let code = jolt_program::build_jolt_program_with_inline_provider(
            elf,
            &mut TracerInlineExpansionProvider::new(),
            RV64IMAC_JOLT_ALL_INLINES,
        )
        .map_err(|error| error.to_string())?;
        let facts = JoltProgramPreprocessing::new(
            code.expanded_bytecode.clone(),
            code.memory_init.clone(),
            MemoryLayout::new(&program.memory(code.program_end - RAM_START_ADDRESS)),
            code.entry_address,
            1 << program.steps.1,
            RV64IMAC_JOLT_ALL_INLINES,
        )
        .map_err(|error| error.to_string())?;
        Ok(Self {
            program,
            #[cfg(feature = "prove")]
            code: Arc::new(code),
            facts: Arc::new(facts),
        })
    }
}
