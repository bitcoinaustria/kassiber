use vstd::prelude::*;

verus! {

// For nonnegative integer msat within the exact Decimal range, cmp13
// distinguishes even adjacent units. Arithmetic is checked independently
// of Decimal parsing, rounding and the event constructors.
type Decimal = u128;
type ResultOf<T> = Result<T, ()>;
#[derive(PartialEq, Eq, Structural, Copy, Clone)]
enum Ordering { Less, Equal, Greater }

fn zero() -> (v: Decimal) ensures v == 0 { 0 }
fn sub(a: &Decimal, b: &Decimal) -> (r: ResultOf<Decimal>)
    requires *a >= *b,
    ensures r == Ok((*a - *b) as u128),
{ Ok(*a - *b) }

fn cmp13(a: &Decimal, b: &Decimal) -> (r: ResultOf<Ordering>)
    ensures r == Ok(if *a < *b { Ordering::Less } else if *a == *b { Ordering::Equal } else { Ordering::Greater }),
{
    Ok(if *a < *b { Ordering::Less } else if *a == *b { Ordering::Equal } else { Ordering::Greater })
}
fn gt13(a: &Decimal, b: &Decimal) -> (r: ResultOf<bool>)
    ensures r == Ok(*a > *b),
{ Ok(*a > *b) }
fn lt13(a: &Decimal, b: &Decimal) -> (r: ResultOf<bool>)
    ensures r == Ok(*a < *b),
{ Ok(*a < *b) }

struct LotView { crypto_in: Decimal }
struct LotState { partial: Vec<Option<Decimal>> }
spec fn balance(original: Decimal, partial: Option<Decimal>) -> Decimal {
    match partial { None => original, Some(n) => n }
}

impl LotState {
    fn available(&self, lots: &Vec<LotView>, lot: usize) -> (r: ResultOf<Option<Decimal>>)
        requires lot < self.partial.len(), lot < lots.len(), lots[lot as int].crypto_in > 0,
        ensures ({
            let n = balance(lots[lot as int].crypto_in, self.partial[lot as int]);
            r == Ok(if n == 0 { None } else { Some(n) })
        }),
    {
// @available
    }

    fn take(&mut self, _lots: &Vec<LotView>, lot: usize, amount: Decimal)
        -> (r: ResultOf<Selection>)
        requires lot < old(self).partial.len(),
        ensures
            final(self).partial@ == old(self).partial@.update(lot as int, Some(0u128)),
            r == Ok(Selection { lot, amount }),
    {
// @reserve
    }
}

struct Selection { lot: usize, amount: Decimal }
struct Cursor { current: Option<(usize, Decimal)> }

impl Cursor {
    fn restore(&self, state: &mut LotState)
        requires self.current.is_some() ==> self.current.unwrap().0 < old(state).partial.len(),
        ensures final(state).partial@ == match self.current {
            None => old(state).partial@,
            Some((i, n)) => old(state).partial@.update(i as int, Some(n)),
        },
    {
// @restore
    }

    // One iteration. Returning from a break completes demand. Continuing
    // leaves the selected lot reserved at zero until another seek.
    fn consume(&mut self, mut needed: Decimal, selection: Selection)
        -> (r: ResultOf<(Decimal, Decimal)>)
        requires needed > 0, selection.amount > 0,
        ensures r.is_ok(), ({
            let (taken, rest) = r.unwrap();
            &&& 0 < taken <= selection.amount
            &&& taken + rest == needed
            &&& (rest > 0 ==> taken == selection.amount)
            &&& (rest == 0 ==> final(self).current == Some((selection.lot, (selection.amount - taken) as u128)))
        }),
    {
// @choose
// @consume
        Ok((amount, needed))
    }
}

fn consumed(needed: &Decimal, available: &Decimal) -> (r: ResultOf<Decimal>)
    ensures r == Ok(if *needed < *available { *needed } else { *available }),
{
// @consumed
}

// Connect reserve, the cursor fragment and the next event's write-back.
// Accounting for an arbitrary prior expenditure makes the bound inductive.
fn spend(state: &mut LotState, lots: &Vec<LotView>, lot: usize, needed: Decimal, spent: Decimal)
    -> (r: ResultOf<(Decimal, Decimal)>)
    requires
        lot < lots.len(), lot < old(state).partial.len(), needed > 0,
        spent < lots[lot as int].crypto_in,
        balance(lots[lot as int].crypto_in, old(state).partial[lot as int]) + spent == lots[lot as int].crypto_in,
    ensures r.is_ok(), ({
        let (taken, rest) = r.unwrap();
        let original = lots[lot as int].crypto_in;
        let left = balance(original, final(state).partial[lot as int]);
        &&& final(state).partial.len() == old(state).partial.len()
        &&& forall |j: int| 0 <= j < old(state).partial.len() && j != lot ==> final(state).partial[j] == old(state).partial[j]
        &&& spent + taken + left == original
        &&& taken + rest == needed
        &&& taken > 0
        &&& (rest == 0 || left == 0)
    }),
{
    let amount = state.available(lots, lot)?.unwrap();
    let selection = finish(state, lots, Some((lot, amount)))?.unwrap();
    let mut cursor = Cursor { current: None };
    let (taken, rest) = cursor.consume(needed, selection)?;
    if rest == 0 { cursor.restore(state); }
    Ok((taken, rest))
}

fn replace(place: &mut Decimal, new: Decimal) -> (v: Decimal)
    ensures v == *old(place), *final(place) == new,
{ let v = *place; *place = new; v }

struct Portion { lot: usize, amount: Decimal }

// One wallet take. Observe the actual lot id, amount pushed, and remainder.
// An early return completes the request. Otherwise the loop continues.
fn take(portion: &mut Portion, mut needed: Decimal)
    -> (r: ResultOf<(Vec<(usize, Decimal)>, Decimal)>)
    requires old(portion).amount > 0, needed > 0,
    ensures r.is_ok(), ({
        let (taken, rest) = r.unwrap();
        &&& taken.len() == 1
        &&& taken[0].0 == old(portion).lot == final(portion).lot
        &&& taken[0].1 > 0
        &&& taken[0].1 + final(portion).amount == old(portion).amount
        &&& taken[0].1 + rest == needed
        &&& (rest == 0 || final(portion).amount == 0)
    }),
{
    let mut taken = Vec::new();
// @take
    Ok((taken, needed))
}

// For a lot with immutable acquisition cost per unit, preserving its quantity
// across wallets also preserves its basis (scaled by any common denominator).
// Quantify over all other holdings and all previously disposed units.
fn move_portion(source: &mut Portion, target: &mut Portion, needed: Decimal,
                Ghost(unit): Ghost<int>, Ghost(other): Ghost<int>, Ghost(initial): Ghost<int>)
    -> (r: ResultOf<Decimal>)
    requires
        needed > 0, old(source).amount > 0,
        old(source).lot == old(target).lot,
        old(source).amount + old(target).amount <= u128::MAX,
        (old(source).amount + old(target).amount + other) * unit == initial,
    ensures
        r.is_ok(),
        final(source).lot == old(source).lot == final(target).lot,
        final(source).amount + final(target).amount == old(source).amount + old(target).amount,
        (final(source).amount + final(target).amount + other) * unit == initial,
        final(target).amount - old(target).amount + r.unwrap() == needed,
{
    let (taken, rest) = take(source, needed)?;
    let (lot, amount) = taken[0];
    assert(lot == target.lot);
    let portion = target;
// @put
    Ok(rest)
}

fn add(a: &Decimal, b: &Decimal) -> (r: ResultOf<Decimal>)
    requires *a + *b <= u128::MAX,
    ensures r == Ok((*a + *b) as u128),
{ Ok(*a + *b) }

struct Fifo { from_index: usize }

// The return branch of Fifo::seek must reserve exactly the slot that the
// search found, with exactly the balance handed to Cursor::consume.
fn finish(state: &mut LotState, lots: &Vec<LotView>, selected: Option<(usize, Decimal)>)
    -> (r: ResultOf<Option<Selection>>)
    requires selected.is_some() ==> selected.unwrap().0 < old(state).partial.len() && selected.unwrap().1 > 0,
    ensures match selected {
        Some((lot, amount)) =>
            r == Ok(Some(Selection { lot, amount }))
            && final(state).partial@ == old(state).partial@.update(lot as int, Some(0u128)),
        None => r == Ok(None) && final(state).partial@ == old(state).partial@,
    },
{
// @finish
}

impl Fifo {
    // Seek within the caller's time bound. Earlier exhausted slots cannot
    // hide an eligible partial lot or cause a future lot to be selected.
    fn first(&mut self, lots: &Vec<LotView>, state: &LotState, bound: usize)
        -> (r: ResultOf<Option<(usize, Decimal)>>)
        requires
            bound < lots.len(), state.partial.len() == lots.len(),
            old(self).from_index <= lots.len(),
            forall |i: int| 0 <= i < lots.len() ==> #[trigger] lots[i].crypto_in > 0,
            forall |i: int| 0 <= i < old(self).from_index ==> state.partial[i] == Some(0u128),
        ensures
            r.is_ok(),
            forall |i: int| 0 <= i < final(self).from_index ==> state.partial[i] == Some(0u128),
            match r.unwrap() {
                Some((i, n)) => i == final(self).from_index && i <= bound && n > 0
                    && n == balance(lots[i as int].crypto_in, state.partial[i as int]),
                None => final(self).from_index > bound,
            },
    {
        let start = self.from_index;
        let mut selected: Option<(usize, Decimal)> = None;
        let mut lot = start;
        while lot <= bound
            invariant_except_break selected.is_none(),
            invariant
                bound < lots.len(), state.partial.len() == lots.len(),
                lot == self.from_index, lot <= lots.len(),
                forall |i: int| 0 <= i < lots.len() ==> #[trigger] lots[i].crypto_in > 0,
                forall |i: int| 0 <= i < lot ==> state.partial[i] == Some(0u128),
            ensures match selected {
                Some((i, n)) => i == self.from_index && i <= bound && n > 0
                    && n == balance(lots[i as int].crypto_in, state.partial[i as int]),
                None => self.from_index > bound,
            },
            decreases lots.len() - lot,
        {
// @seek
            lot += 1;
        }
        Ok(selected)
    }
}
}
