//! This is the only module that parses or executes Wasm. In production it
//! runs solely in a disposable, restricted worker.
use super::{Result, ABI, INVALID, MIB, TRAP};
use wasmi::{
    Config, EnforcedLimits, Engine, ExternType, Linker, Module, Store, StoreLimitsBuilder, ValType,
};
use wasmparser::{Parser, Payload};

const MAX_MEMORY: usize = 32 * MIB;

pub(super) fn evaluate(bytes: &[u8], request: &[u8]) -> Result<Vec<u8>> {
    for item in Parser::new(0).parse_all(bytes) {
        match item.map_err(|_| ABI)? {
            Payload::StartSection { .. } => return Err("Extension start functions are forbidden"),
            Payload::ImportSection(imports) if imports.count() != 0 => {
                return Err("Extension imports are forbidden")
            }
            Payload::MemorySection(memories) => {
                for memory in memories {
                    if memory.map_err(|_| ABI)?.initial > (MAX_MEMORY / 65536) as u64 {
                        return Err(ABI);
                    }
                }
            }
            _ => {}
        }
    }
    let mut config = Config::default();
    config
        .consume_fuel(true)
        .wasm_memory64(false)
        .wasm_multi_memory(false)
        .enforced_limits(EnforcedLimits::strict());
    let module = Module::new(&Engine::new(&config), bytes).map_err(|_| ABI)?;
    let signature = |name, params: &[ValType], result| matches!(module.get_export(name), Some(ExternType::Func(f)) if f.params()==params && f.results()==[result]);
    if module.imports().next().is_some()
        || !matches!(module.get_export("memory"), Some(ExternType::Memory(_)))
        || !signature("kassiber_alloc", &[ValType::I32], ValType::I32)
        || !signature("kassiber_run", &[], ValType::I64)
    {
        return Err(ABI);
    }
    let mut sections = module
        .custom_sections()
        .filter(|s| s.name() == "kassiber.v1");
    let section = sections.next().ok_or(INVALID)?;
    if sections.next().is_some() || section.data().len() > 65536 {
        return Err(INVALID);
    }

    if request.is_empty() {
        Ok(section.data().to_vec())
    } else {
        invoke(&module, request)
    }
}

fn invoke(module: &Module, bytes: &[u8]) -> Result<Vec<u8>> {
    let limits = StoreLimitsBuilder::new()
        .memory_size(MAX_MEMORY)
        .table_elements(16384)
        .instances(1)
        .tables(1)
        .memories(1)
        .trap_on_grow_failure(true)
        .build();
    let engine = module.engine();
    let mut store = Store::new(engine, limits);
    store.limiter(|limits| limits);
    store.set_fuel(100_000_000).map_err(|_| TRAP)?;
    let instance = Linker::new(engine)
        .instantiate_and_start(&mut store, module)
        .map_err(|_| TRAP)?;
    let memory = instance.get_memory(&store, "memory").ok_or(ABI)?;
    let alloc = instance
        .get_typed_func::<u32, u32>(&store, "kassiber_alloc")
        .map_err(|_| ABI)?;
    let run = instance
        .get_typed_func::<(), u64>(&store, "kassiber_run")
        .map_err(|_| ABI)?;
    let ptr = alloc
        .call(&mut store, bytes.len() as u32)
        .map_err(|_| TRAP)?;
    memory
        .write(&mut store, ptr as usize, bytes)
        .map_err(|_| ABI)?;
    let packed = run.call(&mut store, ()).map_err(|_| TRAP)?;
    let len = packed as u32 as usize;
    if len > 2 * MIB {
        return Err("Extension reply exceeds 2 MiB");
    }
    let mut output = vec![0; len];
    memory
        .read(&store, (packed >> 32) as usize, &mut output)
        .map_err(|_| ABI)?;
    Ok(output)
}
