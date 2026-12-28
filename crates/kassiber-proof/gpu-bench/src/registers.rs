//! Stage 4. Use Jolt's cycle-first scanner to return bound rows to the
//! original CPU kernel for the final cycle and address rounds.
use super::{gpu, Buffer, Duration, Instant, F, U};
use jolt_algebra::{Field, Ring};
use jolt_kernels::{
    __device::{
        BoundRegister, OptimizedRegistersReadWrite, RegisterDestinations, RegisterGroup,
        RegisterScan, RegisterScanner,
    },
    KernelError, PrepareKernel, ProofSession, ProverInputs, SumcheckKernel, SumcheckKernelError,
};
use jolt_poly::{BindingOrder, EqPolynomial, GruenSplitEqPolynomial};
use jolt_verifier::stages::stage4::registers_read_write_checking::RegistersReadWriteChecking;
use jolt_witness::JoltWitnessPlane;
use rayon::prelude::*;
use std::sync::{
    atomic::{AtomicUsize, Ordering::Relaxed},
    Mutex,
};

// Use the original rows up to this width. Beyond it a dense register
// file fits in one binding even for the 2^22-cycle fixture (less than 97 MiB).
const TILE: usize = 512;
const HANDOFF: usize = 256;
const CELLS: usize = 129; // 128 registers plus the shared increment
const FIELDS: usize = 6;
static ROUNDS: AtomicUsize = AtomicUsize::new(0);
static MICROS: AtomicUsize = AtomicUsize::new(0);
pub(super) fn report() {
    let rounds = ROUNDS.swap(0, Relaxed);
    assert!(rounds > 9);
    eprintln!(
        "GPU register rounds {rounds} including transfer wait {:?}",
        Duration::from_micros(MICROS.swap(0, Relaxed) as u64)
    );
}

struct Destinations(jolt_witness::RandomAccessRows);
impl RegisterDestinations<F> for Destinations {
    fn download(self: Box<Self>, cycles: usize) -> Result<Vec<Option<u8>>, KernelError<F>> {
        assert_eq!(self.0.cycles(), cycles);
        // All indices were checked before the shared upload.
        Ok(self
            .0
            .trace()
            .proof_rows()
            .par_iter()
            .map(|r| r.rd_index())
            .collect())
    }
}
pub(super) struct Packed {
    pub(super) extra: Buffer,
    pub(super) words: Buffer,
    pub(super) live: usize,
}
impl Packed {
    fn fixture(rows: &[([u64; 4], u32)]) -> Self {
        let dev = gpu();
        let words = rows
            .iter()
            .map(|&([a, b, _, d], _)| [a, 0, b, d])
            .collect::<Vec<_>>();
        let extra = rows
            .iter()
            .map(|&([_, _, v, _], ids)| [0, 0, 0, 0, 0, v as u32, (v >> 32) as u32, ids])
            .collect::<Vec<_>>();
        Self {
            extra: dev.upload(bytemuck::cast_slice(&extra), U::STORAGE),
            words: dev.upload(bytemuck::cast_slice(&words), U::STORAGE),
            live: rows.len(),
        }
    }
}
pub(super) struct Registers;
type Relation = RegistersReadWriteChecking<F>;
impl PrepareKernel<F, Relation> for Registers {
    fn prepare(
        &self,
        session: &mut ProofSession,
        witness: &dyn JoltWitnessPlane<F>,
        inputs: ProverInputs<'_, F, Relation>,
    ) -> Result<Box<dyn SumcheckKernel<F, Relation = Relation>>, KernelError<F>> {
        let t = Instant::now();
        let gamma = inputs.challenges.gamma;
        assert!(OptimizedRegistersReadWrite::supports_scan(&inputs));
        let raw = session.take::<Packed>().expect("instruction upload");
        let rd = Destinations(witness.random_access().expect("resident register trace"));
        assert_eq!(raw.live, rd.0.physical_cycles());
        MICROS.fetch_add(t.elapsed().as_micros() as usize, Relaxed);
        OptimizedRegistersReadWrite::with_scanner(session, inputs, |_, eq| {
            Ok((Scanner::new(raw, gamma, eq.clone()), Box::new(rd)))
        })
    }
}
struct Scanner {
    gamma: F,
    state: Mutex<State>,
}
struct State {
    raw: Option<Packed>,
    tiles: Buffer,
    indexed: bool,
    dense: Option<(Buffer, usize)>,
    eq: GruenSplitEqPolynomial<F>,
}
impl Scanner {
    fn new(raw: Packed, gamma: F, eq: GruenSplitEqPolynomial<F>) -> Self {
        // A fresh zero-initialized buffer per proof. Each tile has 16 masks
        // and three partial sums per register, at most 112 MiB in total.
        // The indices do not depend on the round or transcript challenges.
        let tile_bytes = 128 * (16 * 4 + 3 * 16);
        let tiles = gpu().alloc((raw.live.div_ceil(TILE) * tile_bytes) as u64, U::STORAGE);
        Self {
            gamma,
            state: Mutex::new(State {
                raw: Some(raw),
                tiles,
                indexed: false,
                dense: None,
                eq,
            }),
        }
    }
}
fn unpack(values: &[F], rows: usize) -> Vec<RegisterGroup<F>> {
    // The low two words hold the register boundary. The third is a presence bit.
    let word = |f: &F| bytemuck::cast::<F, [u64; 2]>(*f)[0];
    let mut groups = Vec::with_capacity(rows);
    for row in values.as_chunks::<{ CELLS * FIELDS }>().0 {
        let registers = row[..128 * FIELDS]
            .as_chunks::<FIELDS>()
            .0
            .iter()
            .map(|&[start, end, value, rs1, rs2, wa]| {
                (start != F::from_u64(0)).then(|| BoundRegister {
                    before: word(&start),
                    after: word(&end),
                    value,
                    rs1,
                    rs2,
                    wa,
                })
            })
            .collect();
        groups.push(RegisterGroup {
            registers,
            inc: row[128 * FIELDS + 2],
        });
    }
    groups.resize_with(rows, || RegisterGroup {
        registers: (0..128).map(|_| None).collect(),
        inc: F::from_u64(0),
    });
    groups
}
impl RegisterScanner<F> for Scanner {
    fn scan(
        &self,
        challenges: &[F],
        pairs: usize,
        need_one: bool,
    ) -> Result<RegisterScan<F>, SumcheckKernelError<F>> {
        let t = Instant::now();
        let gpu = gpu();
        let mut state = self.state.lock().unwrap();
        if let Some(&r) = challenges.last() {
            state.eq.round_mut().unwrap().bind(r);
        }
        let inner = state.eq.e_in_current();
        let outer = state.eq.e_out_current();
        assert_eq!(inner.len() * outer.len(), pairs);
        let inner_len = inner.len();
        let eq = [inner, outer].concat();
        let mut params = [0u32; 16];
        params[1] = pairs as u32;
        params[2] = inner_len as u32;
        params[5] = u32::from(need_one);
        params[8..].copy_from_slice(bytemuck::cast_slice(&[
            self.gamma,
            challenges.last().copied().unwrap_or(F::from_u64(0)),
        ]));
        let dummy = gpu.alloc(96, U::STORAGE);
        let buf = |rows: usize| {
            gpu.alloc(
                (rows * CELLS * FIELDS * 16) as u64,
                U::STORAGE | U::COPY_SRC,
            )
        };
        let sums = |rows: usize| gpu.alloc((rows * 3 * 16) as u64, U::STORAGE | U::COPY_SRC);
        let mut partials = Vec::new();
        if let Some(raw) = state.raw.as_ref() {
            let width = 1usize << challenges.len();
            params[0] = width as u32;
            params[3] = raw.live as u32;
            params[4] = u32::from(!state.indexed);
            let point = challenges.iter().rev().copied().collect::<Vec<_>>();
            let mut weights = EqPolynomial::<F>::evals(&point, None);
            // A write contributes to all later pre-write values in the group.
            let mut tail = vec![F::from_u64(0); width];
            for i in (0..width - 1).rev() {
                tail[i] = tail[i + 1] + weights[i + 1];
            }
            weights.extend(tail);
            weights.extend(&eq);
            let blocks = raw.live.div_ceil(TILE);
            let inputs = gpu.upload(bytemuck::cast_slice(&weights), U::STORAGE);
            let meta = gpu.upload(bytemuck::cast_slice(&params), U::UNIFORM);
            let out = buf(if width == TILE { blocks } else { 1 });
            // At the transition the compact shader only writes the dense
            // table. Its first consumer runs on this same device queue.
            let accum = sums(if width == TILE { 1 } else { blocks });
            let read = [&accum];
            partials = gpu.dispatch(
                gpu.compact.get(),
                &[
                    &meta,
                    &raw.words,
                    &raw.extra,
                    &inputs,
                    &dummy,
                    &out,
                    &accum,
                    &state.tiles,
                ],
                [blocks as u32, 1],
                if width == TILE { &[] } else { &read },
            );
            state.indexed = true;
            if width == TILE {
                state.raw = None;
                state.dense = Some((out, blocks));
            }
        }
        if let Some((old, prev)) = state.dense.take() {
            // The first dense scan reuses the table just written for TILE.
            // Subsequent scans bind the previous challenge before sampling.
            let transition = challenges.len() == TILE.ilog2() as usize;
            let updated = if transition { prev } else { prev.div_ceil(2) };
            let blocks = updated.div_ceil(2);
            params[0] = 0;
            params[4] = if transition { 1 } else { 2 };
            params[6] = updated as u32;
            params[7] = prev as u32;
            let meta = gpu.upload(bytemuck::cast_slice(&params), U::UNIFORM);
            let weights = gpu.upload(bytemuck::cast_slice(&eq), U::STORAGE);
            let new = buf(if transition { 1 } else { updated });
            let accum = sums(blocks);
            let done = pairs * 2 <= HANDOFF;
            let bound = if transition { &old } else { &new };
            partials = gpu.dispatch(
                gpu.dense.get(),
                &[
                    &meta,
                    &dummy,
                    &dummy,
                    &weights,
                    &old,
                    &new,
                    &accum,
                    &state.tiles,
                ],
                [blocks as u32, 1],
                &[if done { bound } else { &accum }],
            );
            if done {
                let groups = unpack(&partials, pairs * 2);
                MICROS.fetch_add(t.elapsed().as_micros() as usize, Relaxed);
                return Ok(RegisterScan::Groups(groups));
            }
            state.dense = Some((if transition { old } else { new }, updated));
        }
        let mut total = [F::from_u64(0); 3];
        for part in partials.as_chunks::<3>().0 {
            for i in 0..3 {
                total[i] += part[i];
            }
        }
        ROUNDS.fetch_add(1, Relaxed);
        MICROS.fetch_add(t.elapsed().as_micros() as usize, Relaxed);
        Ok(RegisterScan::Endpoints(
            [total[0], total[1]],
            need_one.then_some(total[2]),
        ))
    }
}
// Independently bind the full register file, including unchanged registers.
// Check every endpoint and each column transferred to the CPU for the tail.
pub(super) fn parity(next: &mut impl FnMut() -> F) {
    let zero = F::from_u64(0);
    let flag = |b: bool| F::from_u64(u64::from(b));
    let live = 3_577usize;
    let domain = 1usize << 19;
    let gamma = next();
    let point = (0..domain.ilog2()).map(|_| next()).collect::<Vec<_>>();
    let mut gruen = GruenSplitEqPolynomial::new(&point, BindingOrder::LowToHigh);
    let mut file = [0u64; 128];
    let mut packed = Vec::new();
    let mut cpu = Vec::new();
    let mut boundaries = vec![file];
    for i in 0..live.next_power_of_two() {
        let bit = |j: usize| ((i * 57 + j) & 127) as u8;
        let a = if i >= live || i % 11 == 0 {
            255
        } else {
            bit(0)
        };
        let b = if i >= live || i % 13 == 0 {
            255
        } else if i % 7 == 0 {
            a
        } else {
            bit(17)
        };
        let d = if i >= live || i % 5 == 0 {
            255
        } else if i % 3 == 0 {
            a
        } else {
            bit(7)
        };
        let read = |reg: u8| file.get(reg as usize).copied().unwrap_or_default();
        let before = read(d);
        let after = if d >= 128 || i % 17 == 0 {
            before
        } else if i % 19 == 0 {
            u64::MAX
        } else {
            u64::MAX.wrapping_sub((i as u64).wrapping_mul(0x9e3779b97f4a7c15))
        };
        if i < live {
            packed.push((
                [read(a), read(b), before, after],
                u32::from_le_bytes([a, b, d, 0]),
            ));
        }
        let cols: [[_; 4]; 128] = std::array::from_fn(|k| {
            [
                F::from_u64(file[k]),
                flag(a == k as u8),
                flag(b == k as u8),
                flag(d == k as u8),
            ]
        });
        cpu.push((cols, F::from_u64(after) - F::from_u64(before)));
        if d < 128 {
            file[d as usize] = after;
        }
        boundaries.push(file);
    }
    let scan = Scanner::new(Packed::fixture(&packed), gamma, gruen.clone());
    let mut binds = Vec::new();
    let mut width = 1;
    loop {
        let need_one = binds.len().is_multiple_of(2);
        let step = scan.scan(&binds, domain / (width * 2), need_one).unwrap();
        let RegisterScan::Endpoints(q, one) = step else {
            let RegisterScan::Groups(groups) = step else {
                unreachable!()
            };
            assert_eq!(groups.len(), domain / width);
            for (i, g) in groups.iter().enumerate() {
                assert_eq!(g.inc, cpu.get(i).map_or(zero, |row| row.1));
                for (j, reg) in g.registers.iter().enumerate() {
                    let touched = packed
                        .iter()
                        .skip(i * width)
                        .take(width)
                        .any(|p| p.1.to_le_bytes()[..3].contains(&(j as u8)));
                    assert_eq!(touched, reg.is_some());
                    if let Some(r) = reg {
                        assert_eq!(r.before, boundaries[i * width][j]);
                        assert_eq!(r.after, boundaries[(i + 1) * width][j]);
                        assert_eq!([r.value, r.rs1, r.rs2, r.wa], cpu[i].0[j]);
                    }
                }
            }
            break;
        };
        let mut want = [zero; 3];
        let inner = gruen.e_in_current();
        let outer = gruen.e_out_current();
        let term = |v: [F; 4], d: F| gamma * (v[1] + gamma * v[2]) * v[0] + v[3] * (v[0] + d);
        let r = next();
        let mix = |a: F, b: F| r.mul_add(b - a, a);
        let mut folded = Vec::new();
        for (i, pair) in cpu.as_chunks::<2>().0.iter().enumerate() {
            let [(lo, d0), (hi, d1)] = pair;
            let eq = inner[i % inner.len()] * outer[i / inner.len()];
            let mut columns = [[zero; 4]; 128];
            for j in 0..128 {
                let diff = std::array::from_fn(|k| hi[j][k] - lo[j][k]);
                want[0] += eq * term(lo[j], *d0);
                want[1] += eq * term(diff, *d1 - *d0);
                want[2] += eq * term(hi[j], *d1);
                columns[j] = std::array::from_fn(|k| mix(lo[j][k], hi[j][k]));
            }
            folded.push((columns, mix(*d0, *d1)));
        }
        assert_eq!(q, [want[0], want[1]], "width {width}");
        assert_eq!(one, need_one.then_some(want[2]));
        cpu = folded;
        binds.push(r);
        gruen.round_mut().unwrap().bind(r);
        width *= 2;
    }
    println!(
        "all {} register rounds and returned columns matched the CPU",
        binds.len()
    );
}
