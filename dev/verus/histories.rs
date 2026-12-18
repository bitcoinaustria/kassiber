//! An individual unit keeps its acquisition tag through every move. Sort
//! the units, remove a prefix, and only then group the result into fragments.
//! No calls to the engine's lot selection, average, or decimal arithmetic.
use super::{buy, compute, generic, mv, sell};
use kassiber_pyjson::BigInt;
use serde_json::{json, Value};

const WALLETS: [&str; 3] = ["A", "B", "C"];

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

#[derive(Clone, Copy, Debug)]
enum Order {
    Fifo,
    Lifo,
    Hifo,
    Lofo,
}

#[derive(Clone, Copy, Debug)]
enum Case {
    Wallet(Order),
    Global(Order),
    Transition(Order),
    WalletAverage,
    GlobalAverage,
    Austria,
}

impl Case {
    fn all() -> impl Iterator<Item = Self> {
        [Order::Fifo, Order::Lifo, Order::Hifo, Order::Lofo]
            .into_iter()
            .flat_map(|o| [Self::Wallet(o), Self::Global(o), Self::Transition(o)])
            .chain([Self::WalletAverage, Self::GlobalAverage, Self::Austria])
    }

    fn rank(self, units: &mut [Unit]) {
        let order = match self {
            Self::Wallet(o) | Self::Global(o) | Self::Transition(o) => o,
            Self::WalletAverage | Self::GlobalAverage | Self::Austria => Order::Fifo,
        };
        units.sort_unstable_by_key(|u| match order {
            Order::Fifo => (0, u.lot),
            Order::Lifo => (0, usize::MAX - u.lot),
            Order::Lofo => (u.price, u.lot),
            Order::Hifo => (usize::MAX - u.price, u.lot),
        });
    }

    fn compute(self, order: [usize; 3], rows: Vec<Value>) -> Value {
        let (country, scope) = match self {
            Self::Austria => (json!({"kind":"at"}), "global"),
            Self::Transition(_) => (json!({"kind":"us"}), "global_then_wallet"),
            Self::Global(_) | Self::GlobalAverage => (generic(), "global"),
            Self::Wallet(_) | Self::WalletAverage => (generic(), "wallet"),
        };
        let method = match self {
            Self::Wallet(o) | Self::Global(o) | Self::Transition(o) => match o {
                Order::Fifo => "fifo",
                Order::Lifo => "lifo",
                Order::Hifo => "hifo",
                Order::Lofo => "lofo",
            },
            Self::WalletAverage | Self::GlobalAverage => "moving_average",
            Self::Austria => "moving_average_at",
        };
        let request = json!({"schema_version":1, "operation":"compute", "method":method,
            "country":country, "pool_scope":scope, "wallet_order":order.map(|i| WALLETS[i]),
            "assets":[{"asset":"BTC", "entries":rows}]});
        let response: Value = serde_json::from_str(&compute(&request.to_string())).unwrap();
        assert_eq!(response["ok"], true, "{}", response["error"]);
        response
    }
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

fn history(seed: u64, case: Case, extended: bool) {
    let change = if extended { 55 } else { 11 };
    let mut rng = Random(seed);
    let at = matches!(case, Case::Austria);
    let average = matches!(
        case,
        Case::Austria | Case::WalletAverage | Case::GlobalAverage
    );
    let transition = matches!(case, Case::Transition(_));
    let universal = matches!(case, Case::Global(_) | Case::GlobalAverage);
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

    // Global and Austrian outputs have no wallet basis. Sell every
    // remaining unit to observe the full cost of these pools instead.
    let liquidate = universal || at;
    for step in 0..(2 * change + if liquidate { WALLETS.len() } else { 0 }) {
        let global = universal || (transition && step < change);
        if transition && step == change {
            case.rank(&mut pooled);
            let mut units = pooled.drain(..);
            for w in order {
                wallets[w].extend(units.by_ref().take(held[w]));
                assert_eq!(wallets[w].len(), held[w]);
            }
            assert!(units.next().is_none());
        }
        let close = step >= 2 * change;
        let from = if close {
            step - 2 * change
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
            "{}-{:02}-{:02}",
            if step < change { 2023 } else { 2025 },
            step / 28 + 1,
            step % 28 + 1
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
                pools.basis[if global { 0 } else { from }] += &pools.denominator * (count * price);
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
            let transfer = !close && !at && rng.below(2) == 0;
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
            let unit_cost = if average && global {
                pools.withdraw(0, units.len(), taxable, 0, 0)
            } else if average {
                pools.withdraw(from, n, spent, moved, to)
            } else {
                0.into()
            };
            held[from] -= spent;
            held[to] += moved;
            case.rank(units);
            // A physical move between wallets in one global pool changes
            // counts only. No acquisition tag leaves with the principal.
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
    let response = case.compute(order, rows);
    let asset = &response["assets"][0];
    let fragments = asset["gain_losses"].as_array().unwrap();
    assert_eq!(fragments.len(), expected.len());
    let scale = BigInt::from(10).pow(places);
    for (gl, f) in fragments.iter().zip(expected) {
        assert_eq!(gl["event"]["row"], f.event, "{f:?}");
        assert_eq!(gl["lot"], f.lot, "{f:?}");
        assert_eq!(
            gl["long_term"],
            !at && f.lot <= change && f.event > change,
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
    if liquidate {
        assert_eq!(held, [0; 3]);
        assert!(pooled.is_empty() && wallets.iter().all(Vec::is_empty));
        assert!(pools.basis.iter().all(|cost| cost == &BigInt::from(0)));
    } else {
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
    let extended = std::env::var("EXTENDED").unwrap() == "1";
    let flag = if extended { " --extended" } else { "" };
    let first = std::env::var("FIRST_SEED").unwrap().parse::<u64>().unwrap();
    let count = std::env::var("SEEDS").unwrap().parse::<u64>().unwrap();
    let end = first.checked_add(count).expect("seed range overflow");
    std::thread::scope(|scope| {
        for case in Case::all() {
            scope.spawn(move || {
                for seed in first..end {
                    if let Err(payload) = std::panic::catch_unwind(|| history(seed, case, extended))
                    {
                        eprintln!("Replay {case:?} with ./dev/verus/production.sh{flag} 1 {seed}");
                        std::panic::resume_unwind(payload);
                    }
                }
            });
        }
    });
}
