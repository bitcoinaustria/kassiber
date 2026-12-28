// Stage 5 RAM read-address claim reduction. Keep addresses resident for both passes.
struct Params { width:u32, height:u32, folding:u32, inner:u32 }
@group(0) @binding(0) var<storage, read> addresses: array<u32>;
@group(0) @binding(1) var<storage, read> weights: array<F>;
@group(0) @binding(2) var<uniform> params: Params;
@group(0) @binding(3) var<storage, read_write> output: array<F>;
@group(0) @binding(4) var<storage, read> factors: array<F>;
@group(0) @binding(5) var<storage, read_write> sums: array<F>;

// Three projections use the high cycle weights. The later fold uses the
// low cycle weights after Jolt has derived them from the transcript.
@compute @workgroup_size(128)
fn main(@builtin(local_invocation_index) lane:u32,
        @builtin(workgroup_id) group:vec3u) {
    let folding = params.folding != 0u;
    let n = select(params.height, params.width, folding);
    let w = select(group.y*n, 0u, folding);
    var result = F(0u);
    for (var k = lane; k < n; k += 128u) {
        let i = select(k*params.width+group.x, group.x*params.width+k, folding);
        let a = addresses[i];
        if a != 0xffffffffu {
            let h = mac(factors[a % params.inner],factors[params.inner + a / params.inner],F(0u));
            result = mac(h,weights[w+k],result);
        }
    }
    let index=group.y*select(params.width,params.height,folding)+group.x;
    let slot=128u*index+lane;
    sums[slot]=result;
    for (var stride=64u; stride>0u; stride>>=1u) {
        storageBarrier();
        if lane < stride {
            sums[slot]=add(sums[slot],sums[slot+stride]);
        }
    }
    if lane == 0u {
        output[index] = sums[slot];
    }
}
