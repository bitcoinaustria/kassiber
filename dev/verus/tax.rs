// Function bodies and constants are filled by assemble.rs from the Rust sources.
use vstd::arithmetic::div_mod::*;
use vstd::arithmetic::mul::*;
use vstd::prelude::*;

verus! {

// The pinned vstd lacks these two standard-library specifications. We use
// their documented semantics only with a strictly positive divisor.
pub assume_specification [u128::div_ceil](x: u128, d: u128) -> (z: u128)
    requires d > 0,
    ensures z == (x as int + d as int - 1) / (d as int);

pub assume_specification [i128::div_euclid](x: i128, d: i128) -> (z: i128)
    requires d > 0,
    ensures z * d <= x < (z + 1) * d;

// g is gross, x the first gross slice, f the fee. The complementary
// calculation avoids multiplying a 65-bit first slice by a 64-bit fee.
proof fn split_law(g: int, x: int, f: int)
    requires g > 0, 0 <= x <= g, 0 <= f <= g,
    ensures
        x * f / g <= x,
        0 <= x * f / g <= f,
        f - x * f / g <= g - x,
        f - ((g - x) * f + g - 1) / g == x * f / g,
{
    let q = x * f / g;
    let r = x * f % g;
    lemma_mul_nonnegative(x, f);
    lemma_div_pos_is_pos(x * f, g);
    lemma_mul_inequality(x, g, f);
    lemma_multiply_divide_le(x * f, g, f);
    lemma_mul_inequality(f, g, x);
    lemma_mul_is_commutative(x, f);
    lemma_multiply_divide_le(x * f, g, x);
    // x*f = q*g + r, so (g-x)*f + g - 1 = (f-q)*g + (g-1-r).
    // The last term is a valid remainder even when r is zero.
    lemma_fundamental_div_mod(x * f, g);
    lemma_mod_bound(x * f, g);
    lemma_mul_is_distributive_sub_other_way(f, g, x);
    lemma_mul_is_distributive_sub_other_way(g, f, q);
    lemma_mul_is_commutative(f, g);
    lemma_mul_is_commutative(q, g);
    lemma_fundamental_div_mod_converse_div((g - x) * f + g - 1, g, f - q, g - 1 - r);
    lemma_mul_inequality(f, g, g - x);
    lemma_mul_is_commutative(f, g - x);
    lemma_mul_is_distributive_add(g, g - x, 1);
    lemma_multiply_divide_lt((g - x) * f + g - 1, g, g - x + 1);
}

// Only the integer part of Event::split_disposal, before Decimal conversion.
struct Row { amount_msat: u64, fee_msat: u64 }
fn first_fee(row: &Row, first: u128) -> (result: u128)
    requires
        0 < row.amount_msat as int + row.fee_msat as int,
        first <= row.amount_msat as int + row.fee_msat as int,
    ensures
        result == (first as int * row.fee_msat as int) / (row.amount_msat as int + row.fee_msat as int),
        result <= first,
        result <= row.fee_msat,
        row.fee_msat - result <= row.amount_msat as int + row.fee_msat as int - first,
{
    proof {
        let g = row.amount_msat as int + row.fee_msat as int;
        let f = row.fee_msat as int;
        let x = first as int;
        let m = u64::MAX as int;
        split_law(g, x, f);
        if x <= m {
            lemma_mul_upper_bound(x, m, f, m);
        } else {
            lemma_mul_upper_bound(g - x, m, f, m);
        }
    }
// @fee
    fee
}

// Project only the fields read by timestamp_regime. Unreadable instants
// must yield an error. Error messages are opaque to this proof.
struct RegimeRow { cutoff_instant: CutoffInstant }
struct ReadInstant { us: i64 }
struct UnreadInstant { error: u64 }
enum CutoffInstant { Read(ReadInstant), Unread(UnreadInstant) }
enum Regime { Alt, Neu }
enum ErrorClass { BuiltinValueError }
struct EngineError;
impl EngineError {
    fn new(_class: ErrorClass, _error: u64) -> Self { EngineError }
}

// @cutoff
fn timestamp_regime(row: &RegimeRow) -> (result: Result<Regime, EngineError>)
    ensures match row.cutoff_instant {
        CutoffInstant::Read(t) =>
            // 2021-03-01 00:00 in Vienna, independently of the engine constant.
            result == Ok(if t.us < 1_614_553_200_000_000 { Regime::Alt } else { Regime::Neu }),
        CutoffInstant::Unread(_) => result is Err,
    },
{
// @regime
}

struct Timestamp { us: i64 }
// @US_PER_SECOND
// @US_PER_DAY
fn elapsed_days(later: &Timestamp, earlier: &Timestamp) -> (n: i128)
    ensures n * 86_400_000_000 <= later.us - earlier.us < (n + 1) * 86_400_000_000,
{
// @elapsed
}

spec fn gregorian_leap(year: int) -> bool {
    if year % 100 == 0 { year % 400 == 0 } else { year % 4 == 0 }
}

fn is_leap(year: i32) -> (leap: bool)
    requires 1 <= year <= 9999,
    ensures leap == gregorian_leap(year as int),
{
// @leap
}

fn month_length(year: i32, month: u32) -> (days: u32)
    requires 1 <= year <= 9999, 1 <= month <= 12,
    ensures
        days == if month == 2 {
            if gregorian_leap(year as int) { 29u32 } else { 28 }
        } else if (month <= 7) == (month % 2 == 1) { 31 } else { 30 },
{
// @month
}
}
