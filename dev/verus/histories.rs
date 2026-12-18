//! An individual unit keeps its acquisition tag through every move. Sort
//! the units, remove a prefix, and only then group the result into fragments.
//! No calls to the engine's lot selection, average, or decimal arithmetic.
use super::{buy, compute, generic, mv, sell};
use kassiber_pyjson::BigInt;
use serde_json::{json, Value};

const WALLETS: [&str; 3] = ["A", "B", "C"];
const CHANGE: usize = 11;

struct Random(u64);
impl Random {
    fn below(&mut self, n: usize) -> usize {
        // SplitMix64. Draws are reproducible across hosts.
        self.0 = self.0.wrapping_add(0x9e3779b97f4a7c15);
        let mut x = self.0;
        x = (x ^ (x >> 30)).wrapping_mul(0xbf58476d1ce4e5b9);
        x = (x ^ (x >> 27)).wrapping_mul(0x94d049bb133111eb);
        ((x ^ (x >> 31)) % n as u64) as usize
    }
}

#[derive(Clone, Copy, Debug)]
struct Unit {
    lot: usize,
    price: usize,
}

fn rank(units: &mut [Unit], method: &str) {
    units.sort_unstable_by_key(|u| match method {
        "fifo" | "moving_average" | "moving_average_at" => (0, u.lot),
        "lifo" => (0, usize::MAX - u.lot),
        "lofo" => (u.price, u.lot),
        "hifo" => (usize::MAX - u.price, u.lot),
        _ => unreachable!(),
    });
}

// Maintain a shared denominator. A withdrawal of k of n units leaves
// (n-k)/n of the basis. The recipient gets only the non-fee fraction.
struct Pools {
    basis: [BigInt; 3],
    denominator: BigInt,
}

impl Pools {
    fn withdraw(
        &mut self,
        from: usize,
        held: usize,
        spent: usize,
        moved: usize,
        to: usize,
    ) -> BigInt {
        let unit = self.basis[from].clone();
        for cost in &mut self.basis {
            *cost *= held;
        }
        self.denominator *= held;
        self.basis[from] -= &unit * spent;
        self.basis[to] += &unit * moved;
        unit
    }
}

#[derive(Debug)]
struct Fragment {
    event: usize,
    lot: usize,
    units: usize,
    proceeds: usize,
    cost: BigInt,
    denominator: BigInt,
}

// Read the wire value as a rational. Reject even one missing msat.
// Only average cost and the resulting gains allow the last few RP2 digits
// to drift. In these small books all fiat values are below 100,000.
fn check(value: &Value, expected: &BigInt, denominator: &BigInt, average: bool) {
    let (digits, exponent) = value.as_str().unwrap().split_once('E').unwrap();
    let exp = exponent.parse::<i32>().unwrap();
    let power = BigInt::from(10).pow(exp.unsigned_abs());
    let mut actual = digits.parse::<BigInt>().unwrap() * denominator;
    let mut target = expected.clone();
    let mut scale = denominator.clone();
    if exp < 0 {
        target *= &power;
        scale *= power;
    } else {
        actual *= power;
    }
    if average {
        let error = (&actual - &target) * BigInt::from(10).pow(22);
        assert!(
            error <= scale && -error <= scale,
            "{value} != {expected}/{denominator}"
        );
    } else {
        assert_eq!(actual, target, "{value} != {expected}/{denominator}");
    }
}

fn history(seed: u64, method: &str, transition: bool) {
    let mut rng = Random(seed);
    let at = method == "moving_average_at";
    let average = at || method == "moving_average";
    // Each unit represents between one msat and one BTC.
    let places = [11, 8, 3, 0][rng.below(4)];
    let quantity = |n: usize| format!("{n}E{}", -(places as i32));
    let mut order = [0, 1, 2];
    order.rotate_left(rng.below(3));
    if rng.below(2) == 1 {
        order.reverse();
    }
    let mut rows = vec![];
    let mut expected = vec![];
    let mut held = [0usize; 3];
    let mut wallets: [Vec<Unit>; 3] = Default::default();
    let mut pooled = vec![];
    let mut pools = Pools {
        basis: Default::default(),
        denominator: 1.into(),
    };
    let one = BigInt::from(1);

    // Every history crosses New Year. An Austrian history closes each
    // independent Neu pool with a sale to expose all its remaining basis.
    for step in 0..(2 * CHANGE + if at { 3 } else { 0 }) {
        let global = transition && step < CHANGE;
        if transition && step == CHANGE {
            rank(&mut pooled, method);
            let mut units = pooled.drain(..);
            for w in order {
                wallets[w].extend(units.by_ref().take(held[w]));
                assert_eq!(wallets[w].len(), held[w]);
            }
            assert!(units.next().is_none());
        }
        let close = step >= 2 * CHANGE;
        let from = if close {
            step - 2 * CHANGE
        } else {
            rng.below(3)
        };
        let n = held[from];
        if close && n == 0 {
            continue;
        }
        let label = WALLETS[from];
        let id = (step + 1) as i64;
        let date = format!(
            "{}-01-{:02}",
            if step < CHANGE { 2023 } else { 2025 },
            step + 1
        );
        let units = if global {
            &mut pooled
        } else {
            &mut wallets[from]
        };
        let mut row = if !close && (n == 0 || rng.below(4) == 0) {
            let count = 1 + rng.below(16);
            let price = 1 + rng.below(12);
            held[from] += count;
            units.extend(std::iter::repeat_n(
                Unit {
                    lot: step + 1,
                    price,
                },
                count,
            ));
            if average {
                pools.basis[from] += &pools.denominator * (count * price);
            }
            let mut row = buy(
                id,
                &date,
                label,
                &quantity(count),
                &format!("{}E0", count * price),
            );
            row["spot_price"] = json!(format!("{price}E{places}"));
            row
        } else {
            let to = (from + 1 + rng.below(2)) % 3;
            let transfer = !at && rng.below(2) == 0;
            let spent = if close || rng.below(4) == 0 {
                n
            } else {
                1 + rng.below(n)
            };
            let taxable = if transfer {
                rng.below(spent.min(4))
            } else {
                spent
            };
            let moved = spent - taxable;
            let price = 1 + rng.below(20);
            let unit_cost = if average {
                pools.withdraw(from, n, spent, moved, to)
            } else {
                0.into()
            };
            held[from] -= spent;
            held[to] += moved;
            rank(units, method);
            // Before the US transition the physical move changes counts
            // only. No acquisition tag leaves the global pool with it.
            let removed: Vec<_> = units
                .drain(..if global { taxable } else { spent })
                .collect();
            for chunk in removed[..taxable].chunk_by(|a, b| a.lot == b.lot) {
                let unit = chunk[0];
                expected.push(Fragment {
                    event: step + 1,
                    lot: unit.lot,
                    units: chunk.len(),
                    proceeds: price * chunk.len(),
                    cost: if average {
                        &unit_cost * chunk.len()
                    } else {
                        (unit.price * chunk.len()).into()
                    },
                    denominator: pools.denominator.clone(),
                });
            }
            if transfer {
                wallets[to].extend_from_slice(&removed[taxable..]);
                mv(
                    id,
                    &date,
                    label,
                    WALLETS[to],
                    &quantity(spent),
                    &quantity(moved),
                    &format!("{price}E{places}"),
                )
            } else {
                let mut row = sell(
                    id,
                    &date,
                    label,
                    &quantity(spent),
                    &format!("{}E0", spent * price),
                );
                row["spot_price"] = json!(format!("{price}E{places}"));
                row
            }
        };
        if at {
            row["notes"] = json!(format!("at_regime=neu at_pool={label}"));
            row["ts"]["vienna_date"] = json!(date);
        }
        rows.push(row);
    }
    let (country, scope) = if at {
        (json!({"kind":"at"}), "global")
    } else if transition {
        (json!({"kind":"us"}), "global_then_wallet")
    } else {
        (generic(), "wallet")
    };
    let request = json!({"schema_version":1, "operation":"compute", "method":method,
        "country":country, "pool_scope":scope, "wallet_order":order.map(|i| WALLETS[i]),
        "assets":[{"asset":"BTC", "entries":rows}]});
    let response: Value = serde_json::from_str(&compute(&request.to_string())).unwrap();
    assert_eq!(response["ok"], true, "{}", response["error"]);
    let asset = &response["assets"][0];
    let fragments = asset["gain_losses"].as_array().unwrap();
    assert_eq!(fragments.len(), expected.len());
    let scale = BigInt::from(10).pow(places);
    for (gl, f) in fragments.iter().zip(expected) {
        assert_eq!(gl["event"]["row"], f.event, "{f:?}");
        assert_eq!(gl["lot"], f.lot, "{f:?}");
        assert_eq!(
            gl["long_term"],
            !at && f.lot <= CHANGE && f.event > CHANGE,
            "{f:?}"
        );
        check(&gl["crypto_amount"], &f.units.into(), &scale, false);
        check(&gl["proceeds"], &f.proceeds.into(), &one, false);
        check(&gl["fiat_cost_basis"], &f.cost, &f.denominator, average);
        check(
            &gl["fiat_gain"],
            &(&f.denominator * f.proceeds - f.cost),
            &f.denominator,
            average,
        );
    }
    if !at {
        let actual = asset["wallet_holdings"].as_array().unwrap();
        assert_eq!(actual.len(), held.iter().filter(|&&n| n > 0).count());
        for (i, label) in WALLETS.iter().enumerate() {
            assert_eq!(wallets[i].len(), held[i]);
            if held[i] == 0 {
                continue;
            }
            let h = actual.iter().find(|h| h["exchange"] == *label).unwrap();
            check(&h["quantity"], &held[i].into(), &scale, false);
            let basis = if average {
                pools.basis[i].clone()
            } else {
                wallets[i].iter().map(|u| u.price).sum::<usize>().into()
            };
            check(&h["cost_basis"], &basis, &pools.denominator, average);
        }
    }
}

#[test]
fn generated_books() {
    let first = std::env::var("FIRST_SEED").unwrap().parse::<u64>().unwrap();
    let count = std::env::var("SEEDS").unwrap().parse::<u64>().unwrap();
    let end = first.checked_add(count).expect("seed range overflow");
    std::thread::scope(|scope| {
        for method in [
            "fifo",
            "lifo",
            "hifo",
            "lofo",
            "moving_average",
            "moving_average_at",
        ] {
            for transition in [false, true] {
                if transition && method.starts_with("moving_average") {
                    continue;
                }
                scope.spawn(move || {
                    for seed in first..end {
                        if let Err(payload) = std::panic::catch_unwind(|| history(seed, method, transition)) {
                            eprintln!("Replay {method} transition={transition} with ./dev/verus/production.sh 1 {seed}");
                            std::panic::resume_unwind(payload);
                        }
                    }
                });
            }
        }
    });
}
