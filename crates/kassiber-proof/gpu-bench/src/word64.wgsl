// Optional wide multiply for adapters with SHADER_INT64.
fn word(a:u32,b:u32,x:u32,y:u32) -> vec2u {
    let z = u64(a)*u64(b) + u64(x) + u64(y);
    return vec2u(u32(z),u32(z >> 32u));
}
