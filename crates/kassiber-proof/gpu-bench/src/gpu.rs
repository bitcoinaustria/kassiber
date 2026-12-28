//! Device operations for trace commitments, instructions, registers and
//! RAM addresses. The CPU creates every challenge and checks the final
//! proof independently.
#[path = "commit.rs"]
mod commit;
#[path = "instruction.rs"]
mod instruction;
#[path = "registers.rs"]
mod registers;
#[path = "shaders.rs"]
mod shaders;
use jolt_akita::AkitaField as F;
use jolt_algebra::{Field, Ring};
use jolt_kernels::{
    __device::CycleScanner, KernelError, OptimizedBackend, PrepareKernel, ProofSession,
    ProverInputs, SumcheckKernel, SumcheckKernelError,
};
use jolt_poly::TensorEqTable;
use jolt_verifier::stages::stage5::ram_ra_claim_reduction::RamRaClaimReduction;
use jolt_witness::JoltWitnessPlane;
use jolt_witness::{witnesses::RemappedRamAddress, WitnessBundle};
use rayon::prelude::*;
use std::{
    sync::{
        atomic::{AtomicUsize, Ordering::Relaxed},
        Mutex, OnceLock,
    },
    time::{Duration, Instant},
};
use wgpu::{Buffer, BufferUsages as U};

const COMMIT: bool = cfg!(feature = "gpu-commit");
const SCANS: bool = !cfg!(feature = "gpu-commit-only");

struct Gpu {
    device: wgpu::Device,
    queue: wgpu::Queue,
    pipeline: Loading,
    inputs: Loading,
    commit: Loading,
    compare_commit: bool,
    compact: Loading,
    dense: Loading,
}
static GPU: OnceLock<Option<Gpu>> = OnceLock::new();
static PENDING: Mutex<Option<std::thread::JoinHandle<Gpu>>> = Mutex::new(None);
static ROUNDS: AtomicUsize = AtomicUsize::new(0);
static MICROS: AtomicUsize = AtomicUsize::new(0);
type Relation = RamRaClaimReduction<F>;
#[derive(WitnessBundle)]
struct Access {
    word: RemappedRamAddress,
}
struct RamAddresses;
impl PrepareKernel<F, Relation> for RamAddresses {
    fn prepare(
        &self,
        _: &mut ProofSession,
        witness: &dyn JoltWitnessPlane<F>,
        inputs: ProverInputs<'_, F, Relation>,
    ) -> Result<Box<dyn SumcheckKernel<F, Relation = Relation>>, KernelError<F>> {
        OptimizedBackend::ram_ra_with_scanner(inputs, |log_t, address| {
            let t = Instant::now();
            let table = TensorEqTable::new(address);
            let trace = witness.random_access().ok_or(KernelError::Unsupported {
                reason: "benchmark requires an in-memory trace",
            })?;
            let n = 1usize << log_t;
            assert_eq!(trace.cycles(), n);
            assert!(table.len() <= u32::MAX as usize);
            let words = (0..n)
                .into_par_iter()
                .map(|i| {
                    let word = trace.window::<Access>(i)?.word.0;
                    match word {
                        None => Ok(u32::MAX),
                        Some(w) if w < table.len() as u64 => Ok(w as u32),
                        Some(_) => Err(KernelError::InvariantViolation {
                            reason: "out-of-range word",
                        }),
                    }
                })
                .collect::<Result<Vec<u32>, KernelError<F>>>()?;
            let scanner = Scanner::new(&words, &table);
            MICROS.fetch_add(t.elapsed().as_micros() as usize, Relaxed);
            Ok(scanner)
        })
    }
}
/// Wait for the driver only at the first device operation. The forced
/// portable proof also compares the commitment with Jolt's CPU sum.
pub fn start(force_u32: bool) -> Session {
    if COMMIT {
        jolt_akita::DEVICE_COMMIT.set(commit::commit).unwrap();
    }
    let mut pending = PENDING.lock().unwrap();
    assert!(pending.is_none() && GPU.get().is_none());
    *pending = Some(std::thread::spawn(move || open_device(force_u32)));
    if SCANS {
        jolt_prover::akita::zk::INSTALL
            .set(|registry, witness| {
                registry.instruction_input = Box::new(instruction::Inputs::start(witness));
                registry.registers_read_write = Box::new(registers::Registers);
                registry.ram_ra_claim_reduction = Box::new(RamAddresses);
            })
            .unwrap();
    }
    Session
}

// A short run can finish while the driver still compiles another pipeline.
// Join the driver threads even when a fixture or a proof is rejected early.
#[must_use]
pub struct Session;
impl Drop for Session {
    fn drop(&mut self) {
        if let Some(device) = opened() {
            for pipeline in [
                &device.inputs,
                &device.compact,
                &device.dense,
                &device.pipeline,
                &device.commit,
            ] {
                if let Some(task) = pipeline
                    .thread
                    .lock()
                    .unwrap_or_else(|e| e.into_inner())
                    .take()
                {
                    let _ = task.join();
                }
            }
        }
    }
}

fn gpu() -> &'static Gpu {
    opened().expect("benchmark GPU unavailable")
}

fn opened() -> Option<&'static Gpu> {
    GPU.get_or_init(|| {
        let task = PENDING
            .lock()
            .unwrap()
            .take()
            .expect("device was not requested");
        task.join().ok()
    })
    .as_ref()
}

// Compile each pipeline independently. In particular, stage 3 must not wait
// for the larger register shader. Keep the two register layouts separate
// with a WGSL override, so the driver can drop the unused half of each.
#[derive(Default)]
struct Loading {
    thread: Mutex<Option<std::thread::JoinHandle<wgpu::ComputePipeline>>>,
    pipeline: OnceLock<wgpu::ComputePipeline>,
}

impl Loading {
    fn new(
        device: &wgpu::Device,
        label: &'static str,
        text: &'static str,
        split: Option<bool>,
        wide: bool,
        t: Instant,
    ) -> Self {
        let device = device.clone();
        let thread = std::thread::spawn(move || {
            let source = shaders::source(wide, text);
            let module = device.create_shader_module(wgpu::ShaderModuleDescriptor {
                label: Some(label),
                source: wgpu::ShaderSource::Wgsl(source.into()),
            });
            let field = [("compact", f64::from(split.unwrap_or(false)))];
            let constants = if split.is_some() { &field[..] } else { &[] };
            let pipe = device.create_compute_pipeline(&wgpu::ComputePipelineDescriptor {
                label: Some(label),
                layout: None,
                module: &module,
                entry_point: Some("main"),
                compilation_options: wgpu::PipelineCompilationOptions {
                    constants,
                    ..Default::default()
                },
                cache: None,
            });
            eprintln!("{label} ready {:?}", t.elapsed());
            pipe
        });
        Self {
            thread: Mutex::new(Some(thread)),
            pipeline: OnceLock::new(),
        }
    }
    fn get(&self) -> &wgpu::ComputePipeline {
        self.pipeline.get_or_init(|| {
            self.thread
                .lock()
                .unwrap()
                .take()
                .expect("pipeline compile task")
                .join()
                .expect("pipeline compilation failed")
        })
    }
}
fn open_device(force_u32: bool) -> Gpu {
    const { assert!(cfg!(target_endian = "little")) };
    let t = Instant::now();
    let instance = wgpu::Instance::new(wgpu::InstanceDescriptor::new_without_display_handle());
    let adapter = pollster::block_on(instance.request_adapter(&wgpu::RequestAdapterOptions {
        power_preference: wgpu::PowerPreference::HighPerformance,
        ..Default::default()
    }))
    .expect("hardware adapter required");
    let info = adapter.get_info();
    assert_ne!(info.device_type, wgpu::DeviceType::Cpu);
    let mut available = if force_u32 {
        wgpu::Features::empty()
    } else {
        adapter.features() & wgpu::Features::SHADER_INT64
    };
    let wide = available.contains(wgpu::Features::SHADER_INT64);
    if cfg!(feature = "host-visible") {
        available |= wgpu::Features::MAPPABLE_PRIMARY_BUFFERS;
        eprintln!("requesting host-visible storage for large scan tables");
    }
    let (device, queue) = pollster::block_on(adapter.request_device(&wgpu::DeviceDescriptor {
        required_features: available,
        ..Default::default()
    }))
    .unwrap();
    eprintln!(
        "{} {:?} init {:?}, u64 {wide}",
        info.name,
        info.backend,
        t.elapsed()
    );
    let compile = |enabled, label, source, split| {
        if enabled {
            Loading::new(&device, label, source, split, wide, t)
        } else {
            Loading::default()
        }
    };
    let commit = compile(COMMIT, "trace commit", shaders::COMMIT, None);
    let inputs = compile(SCANS, "instruction", shaders::INSTRUCTION, None);
    let compact = compile(SCANS, "register prefix", shaders::REGISTERS, Some(true));
    let dense = compile(SCANS, "bound registers", shaders::REGISTERS, Some(false));
    let pipeline = compile(SCANS, "RAM", shaders::RAM, None);
    Gpu {
        device,
        queue,
        pipeline,
        inputs,
        commit,
        compare_commit: force_u32,
        compact,
        dense,
    }
}
pub fn report() {
    // The regtest benchmark runs several proofs in sequence. A pass in an
    // earlier proof cannot satisfy the next proof's device checks.
    if COMMIT {
        commit::report();
    }
    if !SCANS {
        return;
    }
    instruction::report();
    registers::report();
    let rounds = ROUNDS.swap(0, Relaxed);
    assert!(
        rounds >= 2 && rounds.is_multiple_of(2),
        "missing resident projection or fold ({rounds})"
    );
    eprintln!(
        "GPU RAM passes {rounds} including transfers {} us",
        MICROS.swap(0, Relaxed)
    );
}

impl Gpu {
    // On Vulkan this asks for host-visible, cached storage for the large
    // tables. The adapter chooses the heap. No extra CPU readback is made.
    fn storage_usage(bytes: u64, usage: U) -> U {
        if cfg!(feature = "host-visible") && bytes > 16 << 20 && usage.contains(U::STORAGE) {
            usage | U::MAP_READ
        } else {
            usage
        }
    }

    fn upload(&self, contents: &[u8], usage: U) -> Buffer {
        use wgpu::util::DeviceExt;
        self.device
            .create_buffer_init(&wgpu::util::BufferInitDescriptor {
                label: None,
                contents,
                usage,
            })
    }

    fn alloc(&self, bytes: u64, usage: U) -> Buffer {
        self.device.create_buffer(&wgpu::BufferDescriptor {
            label: None,
            size: bytes,
            usage: Self::storage_usage(bytes, usage),
            mapped_at_creation: false,
        })
    }

    fn dispatch(
        &self,
        pipeline: &wgpu::ComputePipeline,
        buffers: &[&Buffer],
        groups: [u32; 2],
        outputs: &[&Buffer],
    ) -> Vec<F> {
        let entries = buffers
            .iter()
            .enumerate()
            .map(|(i, b)| wgpu::BindGroupEntry {
                binding: i as u32,
                resource: b.as_entire_binding(),
            })
            .collect::<Vec<_>>();
        let group = self.device.create_bind_group(&wgpu::BindGroupDescriptor {
            label: None,
            layout: &pipeline.get_bind_group_layout(0),
            entries: &entries,
        });
        let mut enc = self.device.create_command_encoder(&Default::default());
        {
            let mut pass = enc.begin_compute_pass(&Default::default());
            pass.set_pipeline(pipeline);
            pass.set_bind_group(0, &group, &[]);
            pass.dispatch_workgroups(groups[0], groups[1], 1);
        }
        // A subsequent dispatch on the same queue can consume the buffer
        // directly. Only wait when the CPU actually needs the result.
        if outputs.is_empty() {
            self.queue.submit([enc.finish()]);
            return Vec::new();
        }
        let bytes = outputs.iter().map(|b| b.size()).sum();
        let read = self.alloc(bytes, U::COPY_DST | U::MAP_READ);
        let mut offset = 0;
        for out in outputs {
            enc.copy_buffer_to_buffer(out, 0, &read, offset, out.size());
            offset += out.size();
        }
        let idx = self.queue.submit([enc.finish()]);
        let slice = read.slice(..);
        slice.map_async(wgpu::MapMode::Read, |r| r.unwrap());
        self.device
            .poll(wgpu::PollType::Wait {
                submission_index: Some(idx),
                timeout: Some(Duration::from_secs(30)),
            })
            .unwrap();
        let view = slice.get_mapped_range().unwrap();
        let fields = bytemuck::checked::cast_slice::<u8, F>(&view).to_vec();
        drop(view);
        read.unmap();
        fields
    }
}

struct Scanner {
    data: Buffer,
    factors: Buffer,
    inner: u32,
    cycles: usize,
}

impl CycleScanner<F, 3, 1> for Scanner {
    fn build_q(&self, eq: &[Vec<F>; 3], width: usize) -> Result<[Vec<F>; 3], KernelError<F>> {
        assert!(eq.iter().all(|e| e.len() * width == self.cycles));
        Ok(self.project(&eq.concat(), width, false))
    }
    fn fold(self, weights: &[F], height: usize) -> Result<[Vec<F>; 1], SumcheckKernelError<F>> {
        assert_eq!(height * weights.len(), self.cycles);
        Ok(self.project(weights, weights.len(), true))
    }
}

impl Scanner {
    fn new(words: &[u32], table: &TensorEqTable<F>) -> Self {
        let gpu = gpu();
        let data = gpu.upload(bytemuck::cast_slice(words), U::STORAGE);
        let factors = gpu.upload(
            bytemuck::cast_slice(&[table.e_in(), table.e_out()].concat()),
            U::STORAGE,
        );
        Self {
            data,
            cycles: words.len(),
            factors,
            inner: table.e_in().len() as u32,
        }
    }
    fn project<const N: usize>(&self, weights: &[F], width: usize, folding: bool) -> [Vec<F>; N] {
        let t = Instant::now();
        let gpu = gpu();
        let height = self.cycles / width;
        let len = if folding { height } else { width };
        let weights = gpu.upload(bytemuck::cast_slice(weights), U::STORAGE);
        let params = gpu.upload(
            bytemuck::cast_slice(&[width as u32, height as u32, folding as u32, self.inner]),
            U::UNIFORM,
        );
        let out = gpu.alloc((len * N * 16) as u64, U::STORAGE | U::COPY_SRC);
        let sums = gpu.alloc(out.size() * 128, U::STORAGE);
        let fields = gpu.dispatch(
            gpu.pipeline.get(),
            &[&self.data, &weights, &params, &out, &self.factors, &sums],
            [len.try_into().unwrap(), N as u32],
            &[&out],
        );
        let result = std::array::from_fn(|i| fields[i * len..(i + 1) * len].to_vec());
        ROUNDS.fetch_add(1, Relaxed);
        MICROS.fetch_add(t.elapsed().as_micros() as usize, Relaxed);
        result
    }
}

pub fn parity(force_u32: bool) {
    let _session = start(force_u32);
    let mut x = 1u128;
    let mut next = || {
        x = x
            .wrapping_mul(0x2360ed051fc65da44385df649fccf645)
            .wrapping_add(1);
        F::from_u128(x)
    };
    if COMMIT {
        commit::parity(&mut next);
    }
    if !SCANS {
        return;
    }
    for (width, height) in [(1, 2), (32, 64), (128, 128), (1024, 2048)] {
        let point: Vec<_> = (0..23).map(|_| next()).collect();
        let table = TensorEqTable::new(&point[..]);
        let mut words: Vec<u32> = (0..width * height)
            .map(|i| {
                if i % 3 == 0 {
                    u32::MAX
                } else {
                    next().to_canonical_u128() as u32 % table.len() as u32
                }
            })
            .collect();
        words[1] = table.len() as u32 - 1;
        let mut high: [Vec<_>; 3] = std::array::from_fn(|_| (0..height).map(|_| next()).collect());
        high[0][0] = F::from_u128(0u128.wrapping_sub(0x6a238020));
        let low: Vec<_> = (0..width).map(|_| next()).collect();
        let scanner = Scanner::new(&words, &table);
        let q = scanner.build_q(&high, width).unwrap();
        let [folded] = scanner.fold(&low, height).unwrap();
        let h = |i: usize| {
            if words[i] == u32::MAX {
                F::from_u64(0)
            } else {
                table.evaluate_index(words[i] as usize)
            }
        };
        for (i, column) in q.iter().enumerate() {
            for (j, &got) in column.iter().enumerate() {
                let want = (0..height).fold(F::from_u64(0), |acc, k| {
                    h(k * width + j).mul_add(high[i][k], acc)
                });
                assert_eq!(got, want);
            }
        }
        for (j, &got) in folded.iter().enumerate() {
            let want = (0..width).fold(F::from_u64(0), |acc, k| {
                h(j * width + k).mul_add(low[k], acc)
            });
            assert_eq!(got, want);
        }
    }
    println!("all projections and folds matched Jolt");
    instruction::parity(&mut next);
    registers::parity(&mut next);
}
