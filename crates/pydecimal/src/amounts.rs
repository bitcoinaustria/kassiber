//! One definition of a transaction row's principal, fee, wallet movement,
//! signed wallet delta, and priced quantity — for Rust and for SQL.
//!
//! An outgoing transaction stores either fee on top (`amount_includes_fee = false`,
//! `amount = principal`) or fee inside (`amount_includes_fee = true`,
//! `amount = principal + fee`). Both represent the same payment:
//! `principal`, `fee`, and `wallet_movement = principal + fee`.
//! `fiat_value` always values `priced`: the principal, or the fee for a
//! fee-only outgoing row (`principal == 0`).

use num_bigint::BigInt;
use num_traits::Zero;

/// Strip whitespace as CPython's `str.strip` does (including U+001C..U+001F).
fn py_strip(text: &str) -> &str {
    text.trim_matches(|c: char| c.is_whitespace() || ('\u{1c}'..='\u{1f}').contains(&c))
}

/// Whether `direction` is `"outbound"` after CPython-style stripping and
/// ASCII case-folding.
pub fn is_outbound(direction: &str) -> bool {
    py_strip(direction).eq_ignore_ascii_case("outbound")
}

/// Whether `direction` is `"inbound"` after CPython-style stripping and
/// ASCII case-folding.
pub fn is_inbound(direction: &str) -> bool {
    py_strip(direction).eq_ignore_ascii_case("inbound")
}

/// Canonical msat decomposition of one transaction row (`i128`).
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct RowAmounts {
    /// Principal moved (excluding observed fee when `outbound && includes_fee`).
    pub principal: i128,
    /// Observed fee.
    pub fee: i128,
    /// Unsigned wallet movement: `principal + fee` for outbound, `principal` for inbound.
    pub wallet_movement: i128,
    /// Signed wallet balance delta: `+principal` for inbound, `-wallet_movement` for outbound, else `0`.
    pub wallet_delta: i128,
    /// Quantity that `fiat_value` prices: `principal`, or `fee` for a fee-only outbound row.
    pub priced: i128,
}

impl RowAmounts {
    pub fn from_row(direction: &str, amount: i128, fee: i128, includes_fee: bool) -> Self {
        let outbound = is_outbound(direction);
        let inbound = !outbound && is_inbound(direction);
        let principal = if outbound && includes_fee {
            amount - fee
        } else {
            amount
        };
        let wallet_movement = if outbound { principal + fee } else { principal };
        let wallet_delta = if inbound {
            amount
        } else if outbound {
            -wallet_movement
        } else {
            0
        };
        let priced = if outbound && principal == 0 {
            fee
        } else {
            principal
        };
        Self {
            principal,
            fee,
            wallet_movement,
            wallet_delta,
            priced,
        }
    }
}

/// Arbitrary-precision counterpart of [`RowAmounts`] for pure custody vectors.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct BigRowAmounts {
    pub principal: BigInt,
    pub fee: BigInt,
    pub wallet_movement: BigInt,
    pub wallet_delta: BigInt,
    pub priced: BigInt,
}

impl BigRowAmounts {
    pub fn from_row(direction: &str, amount: BigInt, fee: BigInt, includes_fee: bool) -> Self {
        let outbound = is_outbound(direction);
        let inbound = !outbound && is_inbound(direction);
        let principal = if outbound && includes_fee {
            &amount - &fee
        } else {
            amount.clone()
        };
        let wallet_movement = if outbound {
            &principal + &fee
        } else {
            principal.clone()
        };
        let wallet_delta = if inbound {
            amount
        } else if outbound {
            -&wallet_movement
        } else {
            BigInt::zero()
        };
        let priced = if outbound && principal.is_zero() {
            fee.clone()
        } else {
            principal.clone()
        };
        Self {
            principal,
            fee,
            wallet_movement,
            wallet_delta,
            priced,
        }
    }
}

fn col(alias: &str, name: &str) -> String {
    if alias.is_empty() {
        name.to_owned()
    } else {
        format!("{alias}.{name}")
    }
}

/// SQL expression for a transaction row's principal in msat.
/// Pass `""` for unqualified columns or a table alias such as `"t"`.
pub fn principal_msat_sql(alias: &str) -> String {
    let dir = col(alias, "direction");
    let amt = col(alias, "amount");
    let fee = col(alias, "fee");
    let inc = col(alias, "amount_includes_fee");
    format!(
        "(CASE WHEN lower(trim(coalesce({dir}, ''))) = 'outbound' \
         AND coalesce({inc}, 0) != 0 \
         THEN coalesce({amt}, 0) - coalesce({fee}, 0) \
         ELSE coalesce({amt}, 0) END)"
    )
}

/// SQL expression for a transaction row's unsigned wallet movement in msat
/// (`principal + fee` for outbound, `principal` for inbound).
pub fn wallet_debit_msat_sql(alias: &str) -> String {
    let dir = col(alias, "direction");
    let amt = col(alias, "amount");
    let fee = col(alias, "fee");
    let inc = col(alias, "amount_includes_fee");
    format!(
        "(CASE WHEN lower(trim(coalesce({dir}, ''))) = 'outbound' \
         THEN coalesce({amt}, 0) + CASE WHEN coalesce({inc}, 0) != 0 THEN 0 ELSE coalesce({fee}, 0) END \
         ELSE coalesce({amt}, 0) END)"
    )
}

/// SQL expression for a transaction row's signed wallet balance delta in msat
/// (`+amount` for inbound, `-wallet_debit` for outbound, else `0`).
pub fn wallet_delta_msat_sql(alias: &str) -> String {
    let dir = col(alias, "direction");
    let amt = col(alias, "amount");
    let fee = col(alias, "fee");
    let inc = col(alias, "amount_includes_fee");
    format!(
        "(CASE WHEN lower(trim(coalesce({dir}, ''))) = 'inbound' \
         THEN coalesce({amt}, 0) \
         WHEN lower(trim(coalesce({dir}, ''))) = 'outbound' \
         THEN -(coalesce({amt}, 0) + CASE WHEN coalesce({inc}, 0) != 0 THEN 0 ELSE coalesce({fee}, 0) END) \
         ELSE 0 END)"
    )
}

/// SQL expression for the quantity in msat that `fiat_value` prices:
/// `principal`, or `fee` for a fee-only outbound row.
pub fn priced_msat_sql(alias: &str) -> String {
    let dir = col(alias, "direction");
    let fee = col(alias, "fee");
    let principal = principal_msat_sql(alias);
    format!(
        "(CASE WHEN lower(trim(coalesce({dir}, ''))) = 'outbound' AND {principal} = 0 \
         THEN coalesce({fee}, 0) ELSE {principal} END)"
    )
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn both_send_readings_produce_identical_amounts() {
        let on_top = RowAmounts::from_row("outbound", 50_000_000_000, 1_000_000_000, false);
        let inside = RowAmounts::from_row("outbound", 51_000_000_000, 1_000_000_000, true);
        assert_eq!(on_top, inside);
        assert_eq!(on_top.principal, 50_000_000_000);
        assert_eq!(on_top.fee, 1_000_000_000);
        assert_eq!(on_top.wallet_movement, 51_000_000_000);
        assert_eq!(on_top.wallet_delta, -51_000_000_000);
        assert_eq!(on_top.priced, 50_000_000_000);

        let big_top = BigRowAmounts::from_row(
            " OUTBOUND ",
            BigInt::from(50_000_000_000_i64),
            BigInt::from(1_000_000_000_i64),
            false,
        );
        let big_in = BigRowAmounts::from_row(
            "outbound",
            BigInt::from(51_000_000_000_i64),
            BigInt::from(1_000_000_000_i64),
            true,
        );
        assert_eq!(big_top, big_in);
        assert_eq!(big_top.principal, BigInt::from(50_000_000_000_i64));
        assert_eq!(big_top.wallet_movement, BigInt::from(51_000_000_000_i64));
        assert_eq!(big_top.wallet_delta, BigInt::from(-51_000_000_000_i64));
        assert_eq!(big_top.priced, BigInt::from(50_000_000_000_i64));
    }

    #[test]
    fn fee_only_outbound_prices_the_fee_in_both_readings() {
        let on_top = RowAmounts::from_row("outbound", 0, 1_000_000_000, false);
        let inside = RowAmounts::from_row("outbound", 1_000_000_000, 1_000_000_000, true);
        assert_eq!(on_top, inside);
        assert_eq!(on_top.principal, 0);
        assert_eq!(on_top.fee, 1_000_000_000);
        assert_eq!(on_top.wallet_movement, 1_000_000_000);
        assert_eq!(on_top.wallet_delta, -1_000_000_000);
        assert_eq!(on_top.priced, 1_000_000_000);
    }

    #[test]
    fn inbound_ignores_includes_fee_and_credits_amount() {
        let plain = RowAmounts::from_row("inbound", 100_000, 500, false);
        let flagged = RowAmounts::from_row("inbound", 100_000, 500, true);
        assert_eq!(plain, flagged);
        assert_eq!(plain.principal, 100_000);
        assert_eq!(plain.fee, 500);
        assert_eq!(plain.wallet_movement, 100_000);
        assert_eq!(plain.wallet_delta, 100_000);
        assert_eq!(plain.priced, 100_000);
    }

    #[test]
    fn unknown_direction_has_zero_delta() {
        let row = RowAmounts::from_row("", 100, 10, true);
        assert_eq!(row.principal, 100);
        assert_eq!(row.wallet_movement, 100);
        assert_eq!(row.wallet_delta, 0);
        assert_eq!(row.priced, 100);
    }

    #[test]
    fn sql_builders_handle_empty_and_aliased_prefixes() {
        assert!(principal_msat_sql("").contains("coalesce(amount, 0)"));
        assert!(principal_msat_sql("t").contains("coalesce(t.amount, 0)"));
        assert!(wallet_debit_msat_sql("t").contains("t.amount_includes_fee"));
        assert!(wallet_delta_msat_sql("t").contains("t.direction"));
        assert!(priced_msat_sql("t").contains("t.fee"));
    }
}
