//! The two programs a Kassiber Proof can come from.
use std::{borrow::Cow, sync::Arc};

use common::{
    constants::RAM_START_ADDRESS,
    jolt_device::{MemoryConfig, MemoryLayout},
};
use jolt_program::{
    execution::JoltProgram,
    expand::{expand_instruction_with_provider, ExpansionAllocator},
    image::decode_elf,
    preprocess::JoltProgramPreprocessing,
};
use jolt_riscv::{JoltInstructionRow, RV64IMAC_JOLT_ALL_INLINES};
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
pub const ALL: [&Program; 2] = [&REPORT, &FUNDS];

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
#[derive(Clone)]
pub struct Loaded {
    pub program: &'static Program,
    #[cfg(feature = "prove")]
    pub(crate) code: Arc<JoltProgram>,
    pub(crate) facts: Arc<JoltProgramPreprocessing>,
}

impl Loaded {
    /// Only the standalone regtest experiment can load this guest.
    #[cfg(feature = "payment-draft")]
    pub fn payment(elf: &[u8]) -> Result<Self> {
        const PAYMENT: Program = Program {
            name: "regtest-payment",
            advice: 1 << 15,
            output: 1 << 12,
            heap: 1 << 16,
            stack: 1 << 15,
            steps: (20, 20),
        };
        Self::load(&PAYMENT, elf)
    }

    /// Local experiment only. Neither release program lookup nor signed
    /// manifests can dispatch a document to this guest.
    #[cfg(feature = "holdings-draft")]
    pub fn synthetic_holdings(elf: &[u8]) -> Result<Self> {
        const DEMO: Program = Program {
            name: "synthetic-holdings",
            steps: (21, 21),
            ..FUNDS
        };
        Self::load(&DEMO, elf)
    }

    pub fn new(name: &str, elf: &[u8]) -> Result<Self> {
        Self::load(Program::named(name)?, elf)
    }

    fn load(program: &'static Program, elf: &[u8]) -> Result<Self> {
        let code = Program::decode(elf)?;
        #[cfg(feature = "prove")]
        let image = Cow::Borrowed(&code);
        #[cfg(not(feature = "prove"))]
        let image = Cow::Owned(code);
        Ok(Self {
            program,
            facts: program.preprocess(image)?,
            #[cfg(feature = "prove")]
            code: Arc::new(code),
        })
    }
}

impl Program {
    pub(crate) fn named(name: &str) -> Result<&'static Self> {
        ALL.into_iter()
            .find(|program| program.name == name)
            .ok_or_else(|| "unknown program".into())
    }

    pub(crate) fn decode(elf: &[u8]) -> Result<JoltProgram> {
        // Both crates register instructions for hashes and signatures when
        // they are linked. Without a use of their code the linker drops them.
        std::hint::black_box((
            jolt_inlines_sha2::store_inlines as fn() -> _,
            jolt_inlines_secp256k1::store_inlines as fn() -> _,
        ));
        let profile = RV64IMAC_JOLT_ALL_INLINES;
        let image = decode_elf(elf, profile).map_err(|error| error.to_string())?;
        // Jolt pads the table to a power of two including one leading no-op.
        // Reserve that lower bound and convert each sequence immediately.
        // Keeping a whole intermediate instruction vector is costly in Wasm.
        let size = (image.instructions.len() + 1)
            .checked_next_power_of_two()
            .ok_or("program too large")?;
        let mut rows = Vec::new();
        rows.try_reserve_exact(size)
            .map_err(|_| "program too large")?;
        // Jolt assigns virtual registers across instruction boundaries.
        // Keep the same allocator, provider and instruction order throughout.
        let mut allocator = ExpansionAllocator::new();
        let mut provider = TracerInlineExpansionProvider::new();
        for instruction in &image.instructions {
            let expanded = expand_instruction_with_provider(
                instruction,
                &mut allocator,
                &mut provider,
                profile,
            )
            .map_err(|error| error.to_string())?;
            rows.extend(expanded.into_iter().map(JoltInstructionRow::from));
        }
        Ok(JoltProgram::from_rv64_image_with_profile(
            elf.to_vec(),
            rows,
            image,
            profile,
        ))
    }

    // The emulator needs the unpadded image. A checker never executes
    // the guest and can pass its decoded tables straight to Jolt.
    pub(crate) fn preprocess(
        &self,
        image: Cow<'_, JoltProgram>,
    ) -> Result<Arc<JoltProgramPreprocessing>> {
        let layout = MemoryLayout::new(&self.memory(image.program_end - RAM_START_ADDRESS));
        let entry = image.entry_address;
        let (rows, bytes) = match image {
            Cow::Borrowed(code) => (code.expanded_bytecode.clone(), code.memory_init.clone()),
            Cow::Owned(code) => (code.expanded_bytecode, code.memory_init),
        };
        JoltProgramPreprocessing::new(
            rows,
            bytes,
            layout,
            entry,
            1 << self.steps.1,
            RV64IMAC_JOLT_ALL_INLINES,
        )
        .map(Arc::new)
        .map_err(|error| error.to_string())
    }
}

#[cfg(all(test, feature = "prove"))]
#[test]
fn streamed_rows_match_jolts_whole_program_loader() {
    for (name, elf) in crate::PROGRAMS {
        if elf.is_empty() {
            continue;
        }
        let actual = Program::decode(elf).unwrap();
        let expected = jolt_program::build_jolt_program_with_inline_provider(
            elf,
            &mut TracerInlineExpansionProvider::new(),
            RV64IMAC_JOLT_ALL_INLINES,
        )
        .unwrap();
        assert_eq!(actual.entry_address, expected.entry_address, "{name}");
        assert_eq!(actual.program_end, expected.program_end, "{name}");
        assert_eq!(actual.profile, expected.profile, "{name}");
        assert!(actual.elf_bytes() == expected.elf_bytes(), "{name} ELF");
        assert!(actual.memory_init == expected.memory_init, "{name} memory");
        assert!(
            actual.expanded_bytecode == expected.expanded_bytecode,
            "{name} rows"
        );
    }
}
