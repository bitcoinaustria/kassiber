//! Jolt stage 3. Use Jolt's streaming interface so the CPU still handles
//! challenge generation, the small final rounds and all opening checks.
use super::{gpu, Buffer, Duration, Instant, F, U};
use jolt_algebra::{Field, Ring};
use jolt_kernels::{
    __device::{
        InstructionInputScan, InstructionInputScanner, InstructionInputTables,
        StreamingInstructionInput,
    },
    optimized::instruction_input::InstructionInputRow,
    KernelError, PrepareKernel, ProofSession, ProverInputs, SumcheckKernel, SumcheckKernelError,
};
use jolt_poly::{BindingOrder, EqPolynomial, GruenSplitEqPolynomial};
use jolt_verifier::stages::stage3::outputs::InstructionInput;
use jolt_witness::{witnesses::ToField, JoltWitnessPlane};
use rayon::prelude::*;
use std::sync::{
    atomic::{AtomicUsize, Ordering::Relaxed},
    Mutex,
};

const MAX_ROWS: usize = 1 << 22;
const DENSE_ROWS: usize = 1 << 19;
const HOST_ROWS: usize = 1 << 12;
const PAGE: usize = 512;
static ROUNDS: AtomicUsize = AtomicUsize::new(0);
static MICROS: AtomicUsize = AtomicUsize::new(0);
static PACK_MICROS: AtomicUsize = AtomicUsize::new(0);

pub(super) fn report() {
    let rounds = ROUNDS.swap(0, Relaxed);
    assert!(rounds > 1, "missing GPU instruction rounds");
    eprintln!(
        "GPU instruction rounds {rounds} including upload wait {:?}, background packing {:?}",
        Duration::from_micros(MICROS.swap(0, Relaxed) as u64),
        Duration::from_micros(PACK_MICROS.swap(0, Relaxed) as u64)
    );
}

type Upload = std::thread::JoinHandle<Result<Scanner, KernelError<F>>>;
pub(super) struct Inputs(Mutex<Option<Upload>>);
impl Drop for Inputs {
    fn drop(&mut self) {
        // An early return before stage 3 must also finish this attempt's upload.
        if let Some(task) = self.0.get_mut().unwrap_or_else(|e| e.into_inner()).take() {
            let _ = task.join();
        }
    }
}
type Relation = InstructionInput<F>;
impl PrepareKernel<F, Relation> for Inputs {
    fn prepare(
        &self,
        session: &mut ProofSession,
        witness: &dyn JoltWitnessPlane<F>,
        inputs: ProverInputs<'_, F, Relation>,
    ) -> Result<Box<dyn SumcheckKernel<F, Relation = Relation>>, KernelError<F>> {
        let t = Instant::now();
        let task = self.0.lock().unwrap().take().expect("one upload per proof");
        let scanner = task.join().expect("instruction upload failed")?;
        if scanner.rows != 1 << inputs.relation.product_remainder_opening_point().len()
            || witness
                .random_access()
                .is_none_or(|rows| rows.cycles() != scanner.rows)
        {
            return Err(KernelError::Unsupported {
                reason: "unsupported benchmark domain",
            });
        }
        // Stage 4 needs the same words after stage 3 has folded them.
        // Clone the handles, never the data. A retry gets a fresh session.
        if let State::Packed(words, extra) = &*scanner.state.lock().unwrap() {
            session.park(super::registers::Packed {
                words: words.clone(),
                extra: extra.clone(),
                live: witness.random_access().unwrap().physical_cycles(),
            });
        }
        MICROS.fetch_add(t.elapsed().as_micros() as usize, Relaxed);
        Ok(StreamingInstructionInput::with_scanner(inputs, scanner))
    }
}

impl Inputs {
    // Each fresh Jolt attempt installs its own registry and upload. Take a
    // shared view of this attempt's trace, never a global cache of private rows.
    pub(super) fn start(witness: &dyn JoltWitnessPlane<F>) -> Self {
        let trace = witness
            .random_access()
            .expect("benchmark requires resident rows");
        Self(Mutex::new(Some(std::thread::spawn(move || {
            let _ = gpu();
            let t = Instant::now();
            let scan = Self::upload(trace);
            PACK_MICROS.fetch_add(t.elapsed().as_micros() as usize, Relaxed);
            scan
        }))))
    }

    fn upload(trace: jolt_witness::RandomAccessRows) -> Result<Scanner, KernelError<F>> {
        let n = trace.cycles();
        if n > MAX_ROWS {
            return Err(KernelError::Unsupported {
                reason: "unsupported benchmark domain",
            });
        }
        // A window beyond the physical rows returns Jolt's padding. None
        // of the ten source columns depends on a following instruction.
        let live = n.min(trace.physical_cycles() + 1);
        Scanner::new(n, live, |i| {
            let r = trace.window::<InstructionInputRow>(i)?;
            // Three indices share one word. An absent operand is encoded as 255.
            let mut ids = [u8::MAX; 4];
            let mut before = 0;
            if let Some(row) = trace.trace().proof_rows().get(i) {
                for (id, index) in
                    ids.iter_mut()
                        .zip([row.rs1_index(), row.rs2_index(), row.rd_index()])
                {
                    if let Some(reg) = index {
                        if reg >= 128 {
                            return Err(KernelError::InvariantViolation {
                                reason: "register index outside the proof domain",
                            });
                        }
                        *id = reg;
                    }
                }
                before = row.rd_pre_value();
            }
            ids[3] = 0;
            Ok(Packed {
                before,
                ids: u32::from_le_bytes(ids),
                words: [
                    r.rs1_value.0,
                    r.unexpanded_pc.0,
                    r.rs2_value.0,
                    r.rd_write_value.0,
                ],
                flags: u32::from(r.is_rs1.0)
                    | (u32::from(r.is_pc.0) << 1)
                    | (u32::from(r.is_rs2.0) << 2)
                    | (u32::from(r.is_imm.0) << 3)
                    | (u32::from(r.is_rd.0) << 4),
                imm: r.imm.to_field(),
            })
        })
    }
}

struct Packed {
    words: [u64; 4],
    flags: u32,
    imm: F,
    before: u64,
    ids: u32,
}

// Keep each binding within wgpu's portable 128 MiB limit. Initial rows
// occupy 64 bytes across both stages, including all register indices.
struct Scanner {
    rows: usize,
    live: usize,
    state: Mutex<State>,
}

enum State {
    Packed(Buffer, Buffer),
    Dense(Buffer),
}

impl Scanner {
    fn new(
        rows: usize,
        live: usize,
        pack: impl Fn(usize) -> Result<Packed, KernelError<F>> + Sync,
    ) -> Result<Self, KernelError<F>> {
        let gpu = gpu();
        let create = |stride| {
            let size = (live.next_multiple_of(PAGE) * stride) as u64;
            gpu.device.create_buffer(&wgpu::BufferDescriptor {
                label: None,
                size,
                usage: super::Gpu::storage_usage(size, U::STORAGE),
                mapped_at_creation: true,
            })
        };
        let words = create(32);
        let extra = create(32);
        {
            // Write directly to disjoint pages of the upload mappings. No
            // second full trace or read from write-combined memory.
            let mut w = words.get_mapped_range_mut(..).unwrap();
            let mut e = extra.get_mapped_range_mut(..).unwrap();
            let pages = w
                .slice(..)
                .into_chunks::<{ PAGE * 32 }>()
                .0
                .into_iter()
                .zip(e.slice(..).into_chunks::<{ PAGE * 32 }>().0)
                .collect::<Vec<_>>();
            pages.into_par_iter().enumerate().try_for_each(
                |(page, (w, e))| -> Result<(), KernelError<F>> {
                    let w: wgpu::WriteOnly<'_, [u8]> = w.into();
                    let e: wgpu::WriteOnly<'_, [u8]> = e.into();
                    let first = page * PAGE;
                    let entries = w
                        .into_chunks::<32>()
                        .0
                        .into_iter()
                        .zip(e.into_chunks::<32>().0);
                    for (j, (w, e)) in entries.take(live - first).enumerate() {
                        let r = pack(first + j)?;
                        let mut fields = [r.flags; 8];
                        fields[1..5].copy_from_slice(bytemuck::cast_slice(&[r.imm]));
                        fields[5..7].copy_from_slice(&bytemuck::cast::<_, [u32; 2]>(r.before));
                        fields[7] = r.ids;
                        w.write(bytemuck::cast(r.words));
                        e.write(bytemuck::cast(fields));
                    }
                    Ok(())
                },
            )?;
        }
        words.unmap();
        extra.unmap();
        let state = State::Packed(words, extra);
        Ok(Self {
            rows,
            live,
            state: Mutex::new(state),
        })
    }
}

impl InstructionInputScanner<F> for Scanner {
    fn scan(
        &self,
        challenges: &[F],
        gamma: F,
        gruen: &GruenSplitEqPolynomial<F>,
        need_one: bool,
    ) -> Result<InstructionInputScan<F>, SumcheckKernelError<F>> {
        let start = Instant::now();
        let gpu = gpu();
        let inner = gruen.e_in_current();
        let outer = gruen.e_out_current();
        let pairs = inner.len() * outer.len();
        let rows = pairs * 2;
        assert_eq!(rows << challenges.len(), self.rows);
        // Each lane walks a strided subset of the pairs before reducing.
        // Limit the temporary sums to 6 MiB even for a 2^22-cycle proof.
        let groups = pairs.div_ceil(128).min(1024);
        let materialize = rows <= DENSE_ROWS;
        let finish = rows <= HOST_ROWS;
        let mut state = self.state.lock().unwrap();
        let dummy = gpu.alloc(32, U::STORAGE);
        let mut weights = [inner, outer].concat();
        let offset = weights.len();
        let (words, extra, previous) = match &*state {
            State::Packed(words, extra) => {
                let point: Vec<_> = challenges.iter().rev().copied().collect();
                weights.extend(EqPolynomial::<F>::evals(&point, None));
                (words, extra, &dummy)
            }
            State::Dense(table) => (&dummy, &dummy, table),
        };
        let width = weights.len() - offset;
        let weights = gpu.upload(bytemuck::cast_slice(&weights), U::STORAGE);
        let mut params = [0u32; 16];
        params[..7].copy_from_slice(&[
            pairs as u32,
            width as u32,
            inner.len() as u32,
            self.live as u32,
            u32::from(need_one),
            u32::from(materialize),
            offset as u32,
        ]);
        let r = challenges.last().copied().unwrap_or_else(|| F::from_u64(0));
        params[8..].copy_from_slice(bytemuck::cast_slice(&[gamma, r]));
        let params = gpu.upload(bytemuck::cast_slice(&params), U::UNIFORM);
        let size = if materialize { rows * 160 } else { 32 };
        let bound = gpu.alloc(size as u64, U::STORAGE | U::COPY_SRC);
        let sums = gpu.alloc((groups * 48) as u64, U::STORAGE | U::COPY_SRC);
        let scratch = gpu.alloc(sums.size() * 128, U::STORAGE);
        let mut download = vec![&sums];
        if finish {
            download.push(&bound);
        }
        let result = gpu.dispatch(
            gpu.inputs.get(),
            &[
                &params, words, extra, previous, &weights, &bound, &sums, &scratch,
            ],
            [groups as u32, 1],
            &download,
        );
        let (partial, table) = result.split_at(groups * 3);
        let [a, b, c] =
            partial
                .as_chunks::<3>()
                .0
                .iter()
                .fold([F::from_u64(0); 3], |mut acc, v| {
                    for i in 0..3 {
                        acc[i] += v[i];
                    }
                    acc
                });
        let dense = finish.then(|| InstructionInputTables {
            columns: std::array::from_fn(|i| {
                table.as_chunks::<10>().0.iter().map(|r| r[i]).collect()
            }),
            // All rows are present including the padding, so this tail is empty.
            tail: [F::from_u64(0); 10],
        });
        if materialize && !finish {
            *state = State::Dense(bound);
        }
        ROUNDS.fetch_add(1, Relaxed);
        MICROS.fetch_add(start.elapsed().as_micros() as usize, Relaxed);
        Ok(InstructionInputScan {
            terms: [a, b],
            one: need_one.then_some(c),
            dense,
        })
    }
}

// Check every round and every returned column independently from the shader.
pub(super) fn parity(next: &mut impl FnMut() -> F) {
    for (log, padded, need_one) in [
        (1, 0, true),
        (9, 97, false),
        (15, 0, true),
        (20, 200_177, false),
    ] {
        let n = 1usize << log;
        let live = n - padded;
        let point: Vec<F> = (0..log).map(|_| next()).collect();
        let mut gruen = GruenSplitEqPolynomial::new(&point, BindingOrder::LowToHigh);
        let gamma = next();
        let pack = |i: usize| {
            let word = (i as u64).wrapping_mul(0x9e3779b97f4a7c15);
            Packed {
                words: [word, !word, word.rotate_left(17), u64::MAX],
                flags: (i % 32) as u32,
                before: 0,
                ids: 0x00ffffff,
                imm: if i.is_multiple_of(2) {
                    -F::from_u64(1)
                } else {
                    F::from_u128((word as u128) << 64)
                },
            }
        };
        let scanner = Scanner::new(n, live, |i| Ok(pack(i))).unwrap();
        let mut rows: Vec<[F; 10]> = (0..n)
            .into_par_iter()
            .map(|i| {
                let r = pack(i.min(live - 1));
                let [a, b, c, d] = r.words.map(F::from_u64);
                let flag = |j| F::from_u64(u64::from((r.flags >> j) & 1u32));
                [
                    flag(0),
                    a,
                    flag(1),
                    b,
                    flag(2),
                    c,
                    flag(3),
                    r.imm,
                    flag(4),
                    d,
                ]
            })
            .collect();
        let product = |v: [F; 10]| {
            v[4] * v[5] + v[6] * v[7] + v[8] * v[9] + gamma * (v[0] * v[1] + v[2] * v[3])
        };
        let mut challenges = Vec::new();
        loop {
            let got = scanner.scan(&challenges, gamma, &gruen, need_one).unwrap();
            let inner = gruen.e_in_current();
            let outer = gruen.e_out_current();
            let expected: [F; 3] = rows
                .par_chunks_exact(2)
                .enumerate()
                .map(|(i, pair)| {
                    let eq = inner[i % inner.len()] * outer[i / inner.len()];
                    let diff = std::array::from_fn(|j| pair[1][j] - pair[0][j]);
                    [
                        eq * product(pair[0]),
                        eq * product(diff),
                        eq * product(pair[1]),
                    ]
                })
                .reduce(
                    || [F::from_u64(0); 3],
                    |a, b| std::array::from_fn(|i| a[i] + b[i]),
                );
            assert_eq!(got.terms, [expected[0], expected[1]]);
            assert_eq!(got.one, need_one.then_some(expected[2]));
            if let Some(table) = got.dense {
                for (i, column) in table.columns.iter().enumerate() {
                    assert!(column.iter().copied().eq(rows.iter().map(|row| row[i])));
                }
                break;
            }
            let r = next();
            rows = rows
                .par_chunks_exact(2)
                .map(|pair| std::array::from_fn(|j| r.mul_add(pair[1][j] - pair[0][j], pair[0][j])))
                .collect();
            challenges.push(r);
            gruen.round_mut().unwrap().bind(r);
        }
    }
    println!(
        "all {} instruction scans and returned columns matched the CPU",
        ROUNDS.load(Relaxed)
    );
}
