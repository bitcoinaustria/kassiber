// Both custody allocators have the same BigInt loop. At a cursor all earlier
// buckets are full and all later buckets are untouched. Only the current
// offset needs to be stored. Work backwards from the remaining capacity to
// identify each cell's absolute half-open interval on BOTH axes.
use vstd::prelude::*;

verus! {

spec fn suffix(caps: Seq<int>, i: int) -> int
    decreases caps.len() - i,
{
    if 0 <= i < caps.len() { caps[i] + suffix(caps, i + 1) } else { 0 }
}

spec fn valid(caps: Seq<int>, i: int, used: int, remaining: int) -> bool {
    &&& 0 <= i <= caps.len()
    &&& (forall |j: int| 0 <= j < caps.len() ==> caps[j] >= 0)
    &&& 0 <= used <= if i == caps.len() { 0 } else { caps[i] }
    &&& remaining <= suffix(caps, i) - used
}

spec fn position(caps: Seq<int>, i: int, used: int) -> int {
    suffix(caps, 0) - suffix(caps, i) + used
}

// Each recursive call is one skip or emission. The positions of both
// cursors must equal the end of the last cell, including after a zero bucket.
// The decreasing measure rules out stalling on either axis.
proof fn allocate(
    sources: Seq<int>, sinks: Seq<int>, requested: int, remaining: int,
    source: int, sink: int, source_used: int, sink_used: int,
)
    requires
        0 <= remaining <= requested,
        valid(sources, source, source_used, remaining),
        valid(sinks, sink, sink_used, remaining),
        position(sources, source, source_used) == requested - remaining,
        position(sinks, sink, sink_used) == requested - remaining,
    decreases remaining, sources.len() - source + sinks.len() - sink,
{
    if !(// @condition
    ) {
        assert(remaining == 0);
        assert(position(sources, source, source_used) == requested);
        assert(position(sinks, sink, sink_used) == requested);
        return;
    }
    assert(source < sources.len() && sink < sinks.len());
    if // @skip_source
    {
        let next = // @next_source
        ;
        allocate(sources, sinks, requested, remaining, next, sink, 0, sink_used);
        return;
    }
    if // @skip_sink
    {
        let next = // @next_sink
        ;
        allocate(sources, sinks, requested, remaining, source, next, source_used, 0);
        return;
    }
// @amount
    assert(0 < amount <= remaining);
    assert(source_used + amount <= sources[source]);
    assert(sink_used + amount <= sinks[sink]);
    assert(amount == remaining || source_used + amount == sources[source]
        || sink_used + amount == sinks[sink]);
    let end = requested - remaining + amount;
// @advance
    assert(position(sources, source, source_used) == end);
    assert(position(sinks, sink, sink_used) == end);
    allocate(sources, sinks, requested, remaining, source, sink, source_used, sink_used);
}

proof fn admitted(sources: Seq<int>, sinks: Seq<int>, requested: int)
    requires
        requested >= 0,
        forall |i: int| 0 <= i < sources.len() ==> sources[i] >= 0,
        forall |i: int| 0 <= i < sinks.len() ==> sinks[i] >= 0,
{
    let source_total = suffix(sources, 0);
    let sink_total = suffix(sinks, 0);
    if // @insufficient
    {
        assert(requested > source_total || requested > sink_total);
    } else {
        allocate(sources, sinks, requested, requested, 0, 0, 0, 0);
    }
}
}
