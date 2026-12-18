use vstd::prelude::*;

verus! {

// The greatest whole-msat fee within both caps, 1% and 100,000 sats.
fn fee_ceiling(gross: i128) -> (cap: i128)
    requires gross >= 0,
    ensures
        0 <= cap <= 100_000_000,
        cap * 100 <= gross,
        cap == 100_000_000 || (cap + 1) * 100 > gross,
{
// @ceiling
}

// Observe the ranges passed to the claim builder. Identity, classification
// and serialization are outside this arithmetic contract.
struct Answer { classification: String, payment: Option<i128> }

fn push(
    emitted: &mut Vec<(i128, i128)>, _hash: u8, lo: i128, hi: i128, _kind: &str,
)
    requires old(emitted).len() < 2,
    ensures final(emitted)@ == old(emitted)@.push((lo, hi)),
{
    emitted.push((lo, hi));
}

// One iteration of answered. The first claim consumes as much payment as
// fits. Any second claim must cover exactly the rest of the sender's slice.
fn allocate(
    answer: &Answer, hash: u8, start: &i128, end: &i128, requested: i128,
) -> (out: (i128, Vec<(i128, i128)>))
    requires
        0 <= *start < *end,
        0 <= requested <= i64::MAX,
        *start + requested <= i128::MAX,
    ensures
        0 <= out.0 <= requested,
        requested - out.0 <= *end - *start,
        out.0 == 0 || requested - out.0 == *end - *start,
        if 0 < requested < *end - *start {
            out.1.len() == 2 &&
            out.1[0] == (*start, (*start + requested) as i128) &&
            out.1[1] == ((*start + requested) as i128, *end)
        } else {
            out.1.len() == 1 && out.1[0] == (*start, *end)
        },
{
    let mut payment = requested;
    let mut emitted = Vec::new();
// @payment
    (payment, emitted)
}
}
