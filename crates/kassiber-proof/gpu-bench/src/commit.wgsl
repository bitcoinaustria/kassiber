// Sparse segment of Jolt's trace commitment. One lane per output
// coefficient, one workgroup row per column and page.
struct Layout {
    d: u32,
    rank_width: u32,
    page_width: u32,
    pages: u32,
    width: u32,
    reduce: u32,
}
@group(0) @binding(0) var<uniform> shape: Layout;
@group(0) @binding(1) var<storage, read> source: array<F>;
@group(0) @binding(2) var<storage, read> jobs: array<vec2u>;
@group(0) @binding(3) var<storage, read> selected: array<u32>;
@group(0) @binding(4) var<storage, read_write> output: array<F>;

@compute @workgroup_size(64)
fn main(@builtin(workgroup_id) group: vec3u,
        @builtin(local_invocation_index) id: u32,
        @builtin(num_workgroups) groups: vec3u) {
    var job = group.x;
    if shape.reduce == 0u {
        // Schedule neighboring groups on the same matrix page, preserving
        // the column-major layout needed by the second pass.
        let same = groups.x / shape.pages;
        job = (group.x % same) * shape.pages + group.x / same;
    }
    let lane = group.y * 64u + id;
    let out = job * shape.width + lane;
    if shape.reduce != 0u {
        var value = F();
        for (var page = 0u; page < shape.pages; page++) {
            value = add(value, source[(job * shape.pages + page) * shape.width + lane]);
        }
        output[out] = value;
        return;
    }
    let mask = shape.d - 1u;
    let coefficient = lane & mask;
    let start = (lane / shape.d) * shape.rank_width + (job % shape.pages) * shape.page_width;
    let range = jobs[job];
    // Split each word into two unsigned 16-bit digits. At most 4,096
    // contributions per page bound each signed sum strictly inside ±2^28.
    var lo = F();
    var hi = F();
    for (var i = range.x; i < range.y; i++) {
        let v = (selected[i >> 1u] >> ((i & 1u) * 16u)) & 65535u;
        let delta = v & mask;
        let index = start + (v & ~mask) + ((coefficient - delta) & mask);
        let value = source[index];
        // A rotation past coefficient D-1 negates that coefficient.
        let neg = coefficient < delta;
        let lower = value & F(65535u);
        let upper = value >> F(16u);
        lo += select(lower, F() - lower, neg);
        hi += select(upper, F() - upper, neg);
    }
    let bias = F(0x10000000u);
    let scale = F(65536u,0u,0u,0u);
    output[out] = sub(mac(hi + bias,scale,lo + bias), mac(bias,scale,bias));
}
