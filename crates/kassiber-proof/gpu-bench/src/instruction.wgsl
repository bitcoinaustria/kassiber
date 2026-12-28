// Stage 3 instruction inputs. Every cycle has five flag and operand pairs.
// The first rounds fold a compact trace. Once the ten bound columns fit,
// retain them between rounds, reading back only the partial sums.
struct Operand { flag: F, value: F }
struct Terms { at_zero: F, leading: F, at_one: F }
struct Params {
    pairs: u32, width: u32, inner: u32, live: u32,
    need_one: u32, save: u32, offset: u32, pad: u32,
    gamma: F, challenge: F,
}
@group(0) @binding(0) var<uniform> params: Params;
@group(0) @binding(1) var<storage, read> registers: array<vec2u>;
@group(0) @binding(2) var<storage, read> extra: array<u32>;
@group(0) @binding(3) var<storage, read> previous: array<Operand>;
@group(0) @binding(4) var<storage, read> weights: array<F>;
@group(0) @binding(5) var<storage, read_write> bound: array<Operand>;
@group(0) @binding(6) var<storage, read_write> output: array<Terms>;
@group(0) @binding(7) var<storage, read_write> sums: array<Terms>;

fn project(i:u32, col:u32) -> Operand {
    if params.width == 0u {
        let low = previous[10u * i + col];
        let high = previous[10u * i + 5u + col];
        return Operand(mac(params.challenge, sub(high.flag, low.flag), low.flag),
                       mac(params.challenge, sub(high.value, low.value), low.value));
    }

    var flag = F(0u);
    var value = F(0u);
    for (var k = 0u; k < params.width; k++) {
        // The last uploaded row is the witness's own padding row if padded.
        let j = min(params.width*i + k, params.live - 1u);
        let addr = 8u*j;
        let weight = weights[params.offset + k];
        if (extra[addr] & (1u << col)) != 0u {
            flag = add(flag, weight);
        }
        var term: F;
        if col == 3u {
            // Jolt already converted this signed immediate to a field element.
            term = F(extra[addr+1u],extra[addr+2u],extra[addr+3u],extra[addr+4u]);
        } else {
            let slot = select(col, 3u, col == 4u);
            term = F(registers[4u*j + slot], 0u, 0u);
        }
        if params.width == 1u {
            value = term;
        } else {
            value = mac(term, weight, value);
        }
    }
    return Operand(flag,value);
}

fn evaluate(i:u32) -> Terms {
    var a = F(0u);
    var b = F(0u);
    var c = F(0u);
    for (var col = 0u; col < 5u; col++) {
        // Jolt weights the two left operand products by gamma.
        if col == 2u {
            a = mac(params.gamma, a, F(0u));
            b = mac(params.gamma, b, F(0u));
            if params.need_one != 0u { c = mac(params.gamma, c, F(0u)); }
        }
        let lo = project(2u*i, col);
        let hi = project(2u*i+1u, col);
        if params.save != 0u {
            bound[10u*i+col] = lo;
            bound[10u*i+5u+col] = hi;
        }
        a = mac(lo.flag, lo.value, a);
        b = mac(sub(hi.flag, lo.flag), sub(hi.value, lo.value), b);
        if params.need_one != 0u { c = mac(hi.flag, hi.value, c); }
    }
    let eq = mac(weights[i % params.inner], weights[params.inner + i / params.inner], F(0u));
    if params.need_one != 0u { c = mac(eq, c, F(0u)); }
    return Terms(mac(eq, a, F(0u)), mac(eq, b, F(0u)), c);
}

fn combine(a: Terms, b: Terms) -> Terms {
    return Terms(add(a.at_zero, b.at_zero), add(a.leading, b.leading), add(a.at_one, b.at_one));
}

@compute @workgroup_size(128)
fn main(@builtin(local_invocation_index) lane:u32, @builtin(workgroup_id) group:vec3u,
        @builtin(num_workgroups) count:vec3u) {
    let slot = group.x*128u + lane;
    var terms: Terms;
    for (var i = slot; i < params.pairs; i += count.x*128u) {
        terms = combine(terms, evaluate(i));
    }
    sums[slot] = terms;
    for (var stride=64u; stride>0u; stride>>=1u) {
        storageBarrier();
        if lane < stride {
            sums[slot] = combine(sums[slot], sums[slot+stride]);
        }
    }
    if lane == 0u { output[group.x] = sums[slot]; }
}
