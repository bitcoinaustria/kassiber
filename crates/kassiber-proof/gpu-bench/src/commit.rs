//! Experimental one-hot accumulation for Jolt's Akita trace commitment.
use super::{gpu, Instant, F, U};
use jolt_akita::TraceOneHotRows;
use jolt_algebra::Ring;
use rayon::prelude::*;
use std::sync::atomic::{AtomicUsize, Ordering::Relaxed};

static PASSES: AtomicUsize = AtomicUsize::new(0);
const MAX_PAGE: usize = 4096;
// Bound each batch even when all other trace scans are disabled to
// measure the commitment on a device with little available memory.
const BUFFER_LIMIT: usize = 16 << 20;
const HOT: usize = 16;

pub(super) fn report() {
    assert_ne!(PASSES.swap(0, Relaxed), 0, "missing trace commitment");
}

pub(super) fn commit(
    rows: &dyn TraceOneHotRows,
    d: usize,
    k: usize,
    positions: usize,
    ranks: usize,
    matrix: &[F],
) -> (Vec<Vec<F>>, bool) {
    let t = Instant::now();
    assert_eq!(k, HOT);
    assert!(matches!(d, 64 | 128 | 256 | 512));
    assert!(positions.is_power_of_two() && ranks > 0);
    let width = d * ranks;
    assert_eq!(matrix.len(), positions * width);
    assert!(std::mem::size_of_val(matrix) <= 128 << 20);
    let n = rows.num_rows();
    let live = rows.nonzero_prefix_len();
    let columns = rows.num_columns();
    assert!(n.is_power_of_two() && live <= n && n <= 1 << 22 && (1..=64).contains(&columns));
    let block = positions * d / HOT;
    assert!(n.is_multiple_of(block));
    let blocks = n / block;
    let used = live.div_ceil(block).max(1);
    let page = block.min(MAX_PAGE);
    let pages = block / page;
    let count = used * pages;
    // Keep distinct the absent digit and an explicitly committed zero.
    let packed = (0..count)
        .into_par_iter()
        .map(|p| {
            let first = p * page;
            let take = live.saturating_sub(first).min(page);
            let mut selected = vec![0u8; take * columns];
            let mut masks = vec![0u64; take];
            if take > 0 {
                rows.fill_rows_with_masks(first, &mut selected, &mut masks);
            }
            let mut result = vec![Vec::<u16>::new(); columns];
            for (i, (digits, mask)) in selected.chunks_exact(columns).zip(masks).enumerate() {
                for (c, &digit) in digits.iter().enumerate() {
                    if digit != 0 || mask & (1u64 << c) != 0 {
                        assert!(usize::from(digit) < HOT);
                        result[c].push((i * HOT + usize::from(digit)) as u16);
                    }
                }
            }
            result
        })
        .collect::<Vec<_>>();
    let prep = t.elapsed();
    let gpu = gpu();
    let mat = gpu.upload(bytemuck::cast_slice(matrix), U::STORAGE);
    let params = |reduce: u32| {
        gpu.upload(
            bytemuck::cast_slice(&[
                d as u32,
                (positions * d) as u32,
                (page * HOT) as u32,
                pages as u32,
                width as u32,
                reduce,
                0,
                0,
            ]),
            U::UNIFORM,
        )
    };
    let first = params(0);
    let last = params(1);
    let batch = columns
        .min(65535 / count)
        .min(BUFFER_LIMIT / (count * width * 16))
        .min(BUFFER_LIMIT / (count * page * 2));
    assert!(batch > 0 && width / 64 <= 65535);
    let mut result = Vec::with_capacity(columns);
    let mut nz = 0usize;
    for start in (0..columns).step_by(batch) {
        let end = (start + batch).min(columns);
        let jobs = (end - start) * count;
        let mut ranges = Vec::with_capacity(jobs);
        let mut size = 0;
        for c in start..end {
            for p in &packed {
                let next = size + p[c].len();
                ranges.push([size as u32, next as u32]);
                size = next;
            }
        }
        nz += size;
        let spans = gpu.upload(bytemuck::cast_slice(&ranges), U::STORAGE);
        // Pack two entries per word in the mapped buffer. An odd final
        // halfword or a completely empty column is never read.
        let bytes = (size * 2).max(4).next_multiple_of(4) as u64;
        let hot = gpu.device.create_buffer(&wgpu::BufferDescriptor {
            label: None,
            size: bytes,
            usage: U::STORAGE,
            mapped_at_creation: true,
        });
        {
            let mut view = hot.get_mapped_range_mut(..).unwrap();
            let mut rest = view.slice(..);
            for c in start..end {
                for p in &packed {
                    if !p[c].is_empty() {
                        let (mut dest, tail) = rest.split_at(p[c].len() * 2);
                        dest.copy_from_slice(bytemuck::cast_slice(&p[c]));
                        rest = tail;
                    }
                }
            }
        }
        hot.unmap();
        let bytes = (jobs * width * 16) as u64;
        let out = gpu.alloc(bytes / pages as u64, U::STORAGE | U::COPY_SRC);
        let kernel = gpu.commit.get();
        let data = if pages == 1 {
            gpu.dispatch(
                kernel,
                &[&first, &mat, &spans, &hot, &out],
                [jobs as u32, (width / 64) as u32],
                &[&out],
            )
        } else {
            let parts = gpu.alloc(bytes, U::STORAGE);
            gpu.dispatch(
                kernel,
                &[&first, &mat, &spans, &hot, &parts],
                [jobs as u32, (width / 64) as u32],
                &[],
            );
            gpu.dispatch(
                kernel,
                &[&last, &parts, &spans, &hot, &out],
                [(jobs / pages) as u32, (width / 64) as u32],
                &[&out],
            )
        };
        for col in data.chunks_exact(used * width) {
            let mut padded = col.to_vec();
            padded.resize(blocks * width, F::from_u64(0));
            result.push(padded);
        }
    }
    assert_eq!(result.len(), columns);
    PASSES.fetch_add(1, Relaxed);
    eprintln!(
        "GPU trace commitment {nz} entries in {:?}, packing {prep:?}",
        t.elapsed()
    );
    (result, gpu.compare_commit)
}

// Independent scalar sum of each signed rotation, without page packing.
pub(super) fn parity(mut next: impl FnMut() -> F) {
    struct Rows(usize, usize);
    impl TraceOneHotRows for Rows {
        fn num_rows(&self) -> usize {
            self.0
        }
        fn nonzero_prefix_len(&self) -> usize {
            self.1
        }
        fn num_columns(&self) -> usize {
            5
        }
        fn fill_row(&self, row: usize, out: &mut [u8]) {
            if row >= self.1 {
                out.fill(0);
                return;
            }
            out.copy_from_slice(&[0, 0, (row % HOT) as u8, 15, u8::from(row.is_multiple_of(5))]);
        }
        fn committed_digit_zero_mask(&self, row: usize) -> u64 {
            if row >= self.1 {
                return 0;
            }
            2 | (u64::from(row.is_multiple_of(7)) << 2)
        }
    }
    let zero = F::from_u64(0);
    for (d, positions, ranks, n, live) in [
        (64, 16, 1, 128, 0),
        (128, 32, 1, 1024, 503),
        (256, 256, 2, 8192, 4096),
        (512, 256, 1, 16384, 8203),
    ] {
        let rows = Rows(n, live);
        let width = d * ranks;
        let mut matrix = (0..positions * width).map(|_| next()).collect::<Vec<_>>();
        matrix[0] = -F::from_u64(1);
        matrix[1] = zero;
        let result = commit(&rows, d, HOT, positions, ranks, &matrix).0;
        let mut expected = vec![vec![zero; n * HOT / positions * ranks]; rows.num_columns()];
        for i in 0..n {
            let mut digits = [0; 5];
            rows.fill_row(i, &mut digits);
            let mask = rows.committed_digit_zero_mask(i);
            for (column, &hot) in digits.iter().enumerate() {
                if hot == 0 && mask & (1 << column) == 0 {
                    continue;
                }
                let at = i * HOT + usize::from(hot);
                let block = at / (d * positions);
                let ring = at / d % positions;
                let shift = at % d;
                for rank in 0..ranks {
                    let from = (rank * positions + ring) * d;
                    let dest = (block * ranks + rank) * d;
                    for (j, &coefficient) in matrix[from..from + d].iter().enumerate() {
                        let o = &mut expected[column][dest + (j + shift) % d];
                        if j + shift >= d {
                            *o -= coefficient
                        } else {
                            *o += coefficient
                        }
                    }
                }
            }
        }
        assert!(result == expected, "trace commitment at D={d}");
    }
    report();
    eprintln!("GPU trace commitments match the CPU across page and block boundaries");
}
