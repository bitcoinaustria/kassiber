// a*b+x+y fits in two words. Assemble the upper product from 16-bit halves.
fn word(a:u32,b:u32,x:u32,y:u32) -> vec2u {
    let a0 = a & 65535u; let a1 = a >> 16u;
    let b0 = b & 65535u; let b1 = b >> 16u;
    let mid = a1*b0 + ((a0*b0) >> 16u);
    let hi = a1*b1 + (mid >> 16u) + (((mid & 65535u)+a0*b1) >> 16u);
    let t = a*b+x;
    let s = t+y;
    return vec2u(s,hi+u32(t<x)+u32(s<y));
}
