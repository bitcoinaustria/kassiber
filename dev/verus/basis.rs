use vstd::prelude::*;

verus! {

enum Regime { Alt, Neu }

// For unmarked events, both regimes being available must fail. Falling
// through to Neu when neither is available still requires a successful seek.
fn route(marker: Option<Regime>, alt: bool, neu: bool) -> (r: Result<Regime, ()>)
    ensures r == match marker {
        Some(regime) => Ok(regime),
        None => if alt && neu { Err(()) } else if alt { Ok(Regime::Alt) } else { Ok(Regime::Neu) },
    },
{
// @route
}

// Each successful Decimal operation is opaque. Values are expressed at a
// common scale. Never cancel a rounded multiply against a rounded divide.
uninterp spec fn add(a: int, b: int) -> int;
uninterp spec fn sub(a: int, b: int) -> int;
uninterp spec fn mul(a: int, b: int) -> int;
uninterp spec fn div(a: int, b: int) -> int;
uninterp spec fn positive(a: int) -> bool;
uninterp spec fn above(a: int, b: int) -> bool;

spec fn average(qty: int, cost: int) -> int {
// @average
}

spec fn deduct(qty: int, cost: int, amount: int, average: int) -> (int, int) {
// @deduct
    (qty, cost)
}

// The unit cost at which a customer refund leaves the pool.
spec fn refund(value: int, units: int, taken: int, cost: int) -> int {
// @refund
}

spec fn sync(qty: int, cost: int, basis: int, remaining: int, original: int) -> (int, int) {
// @sync
    (qty, cost)
}

spec fn include(neu: bool, lot_pool: int, pool: int) -> bool {
// @include
}

proof fn sync_neu(q: int, c: int, b: int, r: int, total: int, neu: bool, id: int, pool: int)
    requires total > 0, 0 <= r <= total,
    ensures
        include(neu, id, pool) == (neu && id == pool),
        sync(q, c, b, r, total) == (add(q, r), add(c, div(mul(b, r), total))),
{}

proof fn disposal(q: int, c: int, amount: int)
    ensures
        !positive(q) ==> average(q, c) == 0,
        positive(q) ==> average(q, c) == div(c, q),
        positive(q) ==> deduct(q, c, amount, average(q, c)) ==
            (sub(q, amount), sub(c, mul(amount, div(c, q)))),
{}

// For exact operations the unit cost is invariant under a partial disposal.
// This is deliberately conditional, since RP2 recomputes after each fragment.
proof fn exact_average(q: int, c: int, a: int, unit: int)
    requires
        0 < a <= q, unit == average(q, c), q * unit == c,
        sub(q, a) == q - a, mul(a, unit) == a * unit,
        sub(c, a * unit) == c - a * unit,
    ensures
        deduct(q, c, a, unit).1 == deduct(q, c, a, unit).0 * unit,
        a == q ==> deduct(q, c, a, unit) == (0int, 0int),
{
    assert(c - a * unit == (q - a) * unit) by(nonlinear_arith)
        requires q * unit == c;
}

// A refund leaves at its sale's unit value unless the pool holds less.
proof fn refund_unit(value: int, units: int, taken: int, cost: int)
    ensures
        !above(mul(div(value, units), taken), cost) ==>
            refund(value, units, taken, cost) == div(value, units),
        above(mul(div(value, units), taken), cost) ==>
            refund(value, units, taken, cost) == div(cost, taken),
{}

// If the operations are exact and the comparison agrees with exact order, it
// takes the sale's value out of the pool, or all the pool holds, and never
// leaves a negative cost. The comparison itself is fuzzy past 13 places.
proof fn exact_refund(q: int, c: int, value: int, units: int, taken: int, unit: int, left: int)
    requires
        taken > 0, c >= 0, unit == div(value, units),
        above(mul(unit, taken), c) == (mul(unit, taken) > c),
        mul(unit, taken) == unit * taken,
        div(c, taken) * taken == c,
        left == refund(value, units, taken, c),
        mul(taken, left) == taken * left,
        sub(c, taken * left) == c - taken * left,
    ensures
        unit * taken <= c ==> deduct(q, c, taken, left).1 == c - unit * taken,
        unit * taken > c ==> deduct(q, c, taken, left).1 == 0,
        deduct(q, c, taken, left).1 >= 0,
{
    refund_unit(value, units, taken, c);
    assert(taken * left == left * taken) by(nonlinear_arith);
}

spec fn accumulate(moved: int, unit: int, amount: int) -> int {
// @accumulate
}

spec fn debit(source: int, moved: int, quantity: int) -> int {
// @debit
}

spec fn credit(cost: int, moved: int) -> int {
// @credit
}

proof fn wallet_step(source: int, target: int, qty: int, moved: int, unit: int, amount: int)
    ensures
        accumulate(moved, unit, amount) == add(moved, mul(unit, amount)),
        positive(qty) ==> debit(source, moved, qty) == sub(source, moved),
        !positive(qty) ==> debit(source, moved, qty) == 0,
        credit(target, moved) == add(target, moved),
{}

spec fn sum(costs: Seq<int>) -> int
    decreases costs.len(),
{
    if costs.len() == 0 { 0 } else { costs.last() + sum(costs.drop_last()) }
}

proof fn change(costs: Seq<int>, i: int, v: int)
    requires 0 <= i < costs.len(),
    ensures sum(costs.update(i, v)) == sum(costs) + v - costs[i],
    decreases costs.len(),
{
    let next = costs.update(i, v);
    if i == costs.len() - 1 {
        assert(next.drop_last() =~= costs.drop_last());
    } else {
        assert(next.drop_last() =~= costs.drop_last().update(i, v));
        change(costs.drop_last(), i, v);
    }
}

// One arbitrary transition preserves the invariant over every wallet.
// moved is the accumulated cost of the taken portions. A fee or disposal
// has no recipient. Track rounding and empty-wallet write-off separately.
proof fn transfer(costs: Seq<int>, from: int, to: Option<int>, moved: int, qty: int,
                  disposed: int, adjustments: int, initial: int)
    requires
        0 <= from < costs.len(),
        to.is_some() ==> 0 <= to.unwrap() < costs.len() && from != to.unwrap(),
        sum(costs) + disposed + adjustments == initial,
{
    let src = costs[from];
    let after = costs.update(from, debit(src, moved, qty));
    change(costs, from, debit(src, moved, qty));
    let debit_error = if positive(qty) { src - moved - sub(src, moved) } else { src - moved };
    if let Some(i) = to {
        let dst = after[i];
        let final_costs = after.update(i, credit(dst, moved));
        change(after, i, credit(dst, moved));
        let credit_error = dst + moved - add(dst, moved);
        assert(sum(final_costs) + disposed + adjustments + debit_error + credit_error == initial);
        assert(debit_error == 0 && credit_error == 0 ==> sum(final_costs) == sum(costs));
    } else {
        assert(sum(after) + (disposed + moved) + adjustments + debit_error == initial);
    }
}
}
