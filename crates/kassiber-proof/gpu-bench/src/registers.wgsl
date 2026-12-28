override compact:bool;
// Stage 4 register read/write check. In the first round a workgroup
// transposes 512 consecutive cycles into reusable register bitsets. Each lane
// visits that register's reads and writes in order. At 512 bound cycles,
// the table of all 128 registers is small enough to stay on the device.
struct Params {
    width:u32, pairs:u32, inner:u32, live:u32,
    mode:u32, need_one:u32, out_rows:u32, previous_rows:u32,
    gamma:F, challenge:F,
}
struct Cell { before:F, after:F, value:F, r1:F, r2:F, wa:F }
struct Terms { zero:F, leading:F, one:F }
@group(0) @binding(0) var<uniform> p:Params;
@group(0) @binding(1) var<storage,read> words:array<vec2u>;
@group(0) @binding(2) var<storage,read> extra:array<u32>;
@group(0) @binding(3) var<storage,read> weights:array<F>;
@group(0) @binding(4) var<storage,read> previous:array<Cell>;
@group(0) @binding(5) var<storage,read_write> bound:array<Cell>;
@group(0) @binding(6) var<storage,read_write> results:array<Terms>;
struct Tile { marks:array<atomic<u32>,2048>, sums:array<Terms,128> }
@group(0) @binding(7) var<storage,read_write> tiles:array<Tile>;
fn start(c:Cell)->F {return F(c.before.xy,0u,0u);}
fn last(c:Cell)->F {return F(c.after.xy,0u,0u);}
fn missing(c:Cell)->bool {return c.before.z==0u;}
fn combine(x:Terms,y:Terms)->Terms {
    return Terms(add(x.zero,y.zero),add(x.leading,y.leading),add(x.one,y.one));
}
fn scale(q:Terms,i:u32)->Terms {
    let a=2u*p.width;
    let eq=mac(weights[a+i%p.inner],weights[a+p.inner+i/p.inner],F(0u));
    return Terms(mac(q.zero,eq,F(0u)),mac(q.leading,eq,F(0u)),mac(q.one,eq,F(0u)));
}
fn sel(c:Cell)->F {return mac(p.gamma,mac(p.gamma,c.r2,c.r1),c.wa);}
fn eval(x:Cell, y:Cell)->Terms {
    let v0=select(x.value,start(y),missing(x));
    let v1=select(y.value,last(x),missing(y));
    let a=sel(x);
    let b=sel(y);
    let zero=F(0u);
    var one=zero;
    if p.need_one!=0u { one=mac(b,v1,zero); }
    return Terms(mac(a,v0,zero),mac(sub(b,a),sub(v1,v0),zero),one);
}
fn write_delta(row:u32)->F {
    return sub(F(words[4u*row+3u],0u,0u),F(extra[row*8u+5u],extra[row*8u+6u],0u,0u));
}
// Prefix weights fold cycles in little-endian order. A write affects
// subsequent pre-write values only, hence the exclusive suffix sum.
fn update(old:Cell,r:u32,reg:u32)->Cell {
    let flags=extra[8u*(r)+7u];
    let read1=(flags&255u)==reg;
    let read2=((flags>>8u)&255u)==reg;
    let write=(flags>>16u)==reg;
    let j=r%p.width;
    let w=weights[j];
    var c=old;
    if missing(c) {
        var first=vec2u(extra[8u*r+5u],extra[8u*r+6u]);
        if read1 {first=words[4u*r];} else if read2 {first=words[4u*r+2u];}
        c.before=F(first,1u,0u);
        c.after=c.before;
        c.value=start(c);
    }
    if read1 {c.r1=add(c.r1,w);}
    if read2 {c.r2=add(c.r2,w);}
    if write {
        c.wa=add(c.wa,w);
        c.after=F(words[4u*r+3u],1u,0u);
        c.value=mac(weights[p.width+j],write_delta(r),c.value);
    }
    return c;
}
// This is the single increment column, shared by every register.
fn changes(row:u32)->Cell {
    var c:Cell;
    for(var j=0u;j<p.width && row+j<p.live;j++) {
        if (extra[8u*(row+j)+7u]>>16u)<128u {
            let w=weights[j];
            c.wa=add(c.wa,w);
            c.value=mac(w,write_delta(row+j),c.value);
        }
    }
    c.before.z=1u;
    return c;
}
fn sparse(base:u32,lane:u32)->Terms {
    var q:Terms;
    var left:Cell;
    var right:Cell;
    var pair=0xffffffffu;
    for(var k=0u;k<16u;k++) {
        var mask=atomicLoad(&tiles[base/512u].marks[128u*k+lane]);
        while mask!=0u {
            let r=base+32u*k+firstTrailingBit(mask);
            mask=mask&(mask-1u);
            let row=r/p.width;
            if pair!=row/2u {
                if pair!=0xffffffffu { q=combine(q,scale(eval(left,right),pair)); }
                left=Cell(); right=Cell(); pair=row/2u;
            }
            if (row&1u)==0u || p.width==512u {left=update(left,r,lane);}
            else {right=update(right,r,lane);}
        }
    }
    if p.width==512u {
        let out=(base/512u)*129u;
        bound[out+lane]=left;
        if lane==0u { bound[out+128u]=changes(base); }
        return q;
    }
    if pair!=0xffffffffu { q=combine(q,scale(eval(left,right),pair)); }
    for(var j=lane*2u*p.width;j<512u && base+j<p.live;j+=256u*p.width) {
        let inc=eval(changes(base+j),changes(base+j+p.width));
        q=combine(q,scale(inc,(base+j)/(2u*p.width)));
    }
    return q;
}
fn fold(a:F,b:F)->F {return mac(p.challenge,sub(b,a),a);}
fn load(row:u32, lane:u32)->Cell {
    if row>=p.previous_rows {
        var c:Cell;
        if lane==128u { c.before.z=1u; }
        return c;
    }
    return previous[row*129u+lane];
}
fn join_rows(row:u32, lane:u32)->Cell {
    if p.mode==1u {return load(row,lane);}
    let a=load(2u*row,lane);
    let b=load(2u*row+1u,lane);
    let before=select(a.before,b.before,missing(a));
    let after=select(b.after,a.after,missing(b));
    let low=select(a.value,start(b),missing(a));
    let high=select(b.value,last(a),missing(b));
    let c=Cell(before,after,fold(low,high),fold(a.r1,b.r1),fold(a.r2,b.r2),fold(a.wa,b.wa));
    if row<p.out_rows {bound[row*129u+lane]=c;}
    return c;
}
fn mark(tile:u32,i:u32,reg:u32) {
    if reg<128u {
        atomicOr(&tiles[tile].marks[(i/32u)*128u+reg],1u<<(i%32u));
    }
}
@compute @workgroup_size(128)
fn main(@builtin(local_invocation_index) lane:u32, @builtin(workgroup_id) g:vec3u) {
    var q:Terms;
    if compact {
        let base=g.x*512u;
        if p.mode==1u {
            for(var i=lane;i<512u && base+i<p.live;i+=128u) {
                let ids=extra[8u*(base+i)+7u];
                mark(g.x,i,ids&255u);
                mark(g.x,i,(ids>>8u)&255u);
                mark(g.x,i,ids>>16u);
            }
            storageBarrier();
        }
        q=sparse(base,lane);
        // This dispatch only materializes the first dense table.
        if p.width==512u { return; }
    } else {
        let r=g.x*2u;
        let lo=join_rows(r,lane);
        let hi=join_rows(r+1u,lane);
        if !missing(lo) || !missing(hi) {q=eval(lo,hi);}
        if lane==0u {
            q=combine(q,eval(join_rows(r,128u),join_rows(r+1u,128u)));
        }
    }
    tiles[g.x].sums[lane]=q;
    for (var stride=64u;stride>0u;stride>>=1u) {
        storageBarrier();
        if lane<stride {
            tiles[g.x].sums[lane]=combine(tiles[g.x].sums[lane],tiles[g.x].sums[lane+stride]);
        }
    }
    if lane==0u {
        var result=tiles[g.x].sums[0];
        if !compact {result=scale(result,g.x);}
        results[g.x]=result;
    }
}
