alias F = vec4<u32>;
const C = 0x6a23801fu;
struct Wide { low: F, high: u32 }

// Field elements use the four little-endian words of Jolt's Akita field.
fn row(a:F,b:u32,x:F) -> Wide {
    let t = word(a.x,b,x.x,0u);
    let u = word(a.y,b,x.y,t.y);
    let v = word(a.z,b,x.z,u.y);
    let w = word(a.w,b,x.w,v.y);
    return Wide(F(t.x,u.x,v.x,w.x),w.y);
}
fn shift(t:Wide) -> F {return F(t.low.yzw,t.high);}
fn mac(a:F,r:F,lo:F) -> F {
    let p0 = row(a,r.x,lo);
    let p1 = row(a,r.y,shift(p0));
    let p2 = row(a,r.z,shift(p1));
    let p3 = row(a,r.w,shift(p2));
    let low = F(p0.low.x,p1.low.x,p2.low.x,p3.low.x);
    let first = row(shift(p3),C,low);
    let second = row(F(first.high,0u,0u,0u),C,first.low);
    let final_value = row(F(second.high,0u,0u,0u),C,second.low).low;
    let normalized = row(F(1u,0u,0u,0u),C,final_value);
    return select(final_value,normalized.low,normalized.high != 0u);
}
fn add(a:F,b:F) -> F {
    let v = row(a,1u,b);
    let normalized = row(F(1u,0u,0u,0u),C,v.low);
    return select(v.low,normalized.low,(v.high | normalized.high) != 0u);
}
// Add p - b. Propagate a borrow from the low word through any all-ones limbs.
fn sub(a:F, b:F) -> F {
    let p = F(0x95dc7fe1u, 0xffffffffu, 0xffffffffu, 0xffffffffu);
    let y = b.x > p.x;
    let z = y && b.y == p.y;
    let w = z && b.z == p.z;
    return add(a, p - b - F(0u, u32(y), u32(z), u32(w)));
}
