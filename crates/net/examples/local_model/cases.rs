//! Deterministic observations. No opening balances, price quotes or tax assumptions.
use serde_json::{json, Value};

pub struct Case {
    pub id: String,
    pub skill: &'static str,
    pub prompt: String,
    pub key: Value,
    pub pilot: bool,
}

pub struct Row {
    pub wallet: String,
    pub date: String,
    pub asset: &'static str,
    pub signed: i64, // signed principal in msat, fee separate
    pub fee: i64,
    pub note: &'static str,
}

pub struct Book {
    seed: usize,
    pub labels: Vec<String>,
    pub rows: Vec<Row>,
}

pub const BOOKS: usize = 10;

fn sats(n: i64) -> String {
    let sign = if n < 0 { "-" } else { "" };
    let n = n.abs();
    format!("{sign}{}.{:03}", n / 1000, n % 1000)
}

impl Book {
    pub fn new(seed: usize) -> Self {
        let n = seed as i64;
        let mut labels = vec![format!("Summit{seed}"), format!("Harbor{seed}")];
        for i in 0..seed % 4 {
            labels.push(format!("Reserve{i}"));
        }
        let mut rows = Vec::new();
        let year = 2016 + seed;
        let mut add = |wallet: usize, day: &str, asset, signed, fee, note| {
            let y = if day.starts_with("12") {
                year
            } else {
                year + 1
            };
            rows.push(Row {
                wallet: labels[wallet].clone(),
                date: format!("{y}-{day}"),
                asset,
                signed,
                fee,
                note,
            });
        };
        let base = 300_000_000 + 37_191 * n;
        let other = base + [0, -31_007, 25_520][seed % 3];
        add(0, "12-02", "BTC", base, 0, "Invoice Cedar");
        add(1, "12-08", "BTC", other, 0, "Invoice Oak");
        add(
            seed % 2,
            if seed % 3 == 2 { "01-04" } else { "12-19" },
            "BTC",
            1_001 + n * 117,
            0,
            "Change rebate",
        );
        add(
            0,
            "12-31",
            "BTC",
            -10_101_000 - n,
            8_000 * (n % 3),
            "Hosting",
        );
        add(1, "01-01", "BTC", 20_000_000 + n, 0, "Invoice Cedar");
        add(
            1,
            "01-09",
            "BTC",
            -20_000_000 - n + (n % 3 - 1) * 5_000_000,
            0,
            "Supplies",
        );
        add(
            seed % 2,
            "01-13",
            "LBTC",
            850_000_000 + n,
            0,
            "Invoice Cedar",
        );
        for i in 0..seed % 5 {
            let month = if i == 0 && seed % 3 == 1 { "12" } else { "01" };
            add(
                i % 2,
                &format!("{month}-2{i}"),
                "BTC",
                -1_000_000 - n * 101 - i as i64,
                23_000,
                "Hosting",
            );
        }
        if seed % 2 == 1 {
            add(0, "12-12", "LBTC", 50_000_000, 0, "Invoice Oak");
            add(0, "01-29", "BTC", 31_000_000 + n, 0, "Refund");
        }
        Self { seed, labels, rows }
    }

    pub fn cases(&self) -> Vec<Case> {
        let rows = &self.rows;
        let btc: Vec<_> = rows.iter().filter(|r| r.asset == "BTC").collect();
        let incoming: Vec<_> = btc.iter().copied().filter(|r| r.signed > 0).collect();
        let outgoing: Vec<_> = btc.iter().copied().filter(|r| r.signed < 0).collect();
        let a = &self.labels[self.seed % 2];
        let b = &self.labels[1 - self.seed % 2];
        let year = 2016 + self.seed;
        let next = year + 1;
        let december = format!("{year}-12");
        let dec = |r: &&Row| r.date.starts_with(&december);
        let jan = |r: &&Row| !dec(r);
        let sum = |rs: &[&Row]| rs.iter().map(|r| r.signed).sum::<i64>();
        let movement = |r: &&Row| r.signed - r.fee;
        let net = btc.iter().map(movement).sum::<i64>();
        let jan_net = btc
            .iter()
            .copied()
            .filter(jan)
            .map(|r| r.signed - r.fee)
            .sum::<i64>();
        let net_a = btc
            .iter()
            .filter(|r| &r.wallet == a)
            .map(movement)
            .sum::<i64>();
        let debit = -sum(&outgoing);
        let fees = outgoing.iter().map(|r| r.fee).sum::<i64>();
        let peak = incoming.iter().map(|r| r.signed).max().unwrap();
        let mut winners: Vec<_> = incoming
            .iter()
            .filter(|r| r.signed == peak)
            .map(|r| &r.wallet)
            .collect();
        winners.sort();
        let amount_a = incoming
            .iter()
            .filter(|r| &r.wallet == a)
            .map(|r| r.signed)
            .sum::<i64>();
        let amount_b = sum(&incoming) - amount_a;
        let leader = match amount_a.cmp(&amount_b) {
            std::cmp::Ordering::Greater => Some(a),
            std::cmp::Ordering::Less => Some(b),
            std::cmp::Ordering::Equal => None,
        };
        let cedar: Vec<_> = incoming
            .iter()
            .copied()
            .filter(|r| r.note == "Invoice Cedar")
            .collect();
        let refund = btc.iter().find(|r| r.note == "Refund");
        let lbtc = rows.len() - btc.len();
        let first = rows.iter().map(|r| &r.date).min().unwrap();
        let last = rows.iter().map(|r| &r.date).max().unwrap();
        let mut cases = vec![];
        let mut task = |skill, name: &str, question: String, key| {
            let pilot = cases.len() % BOOKS == self.seed;
            cases.push(Case {
                id: format!("b{}-{name}", self.seed),
                skill,
                prompt: format!(
                    "{question} Use the current book's observations. Dates are UTC. \
                    Return only the specified JSON array. Use JSON integers for counts and msat, \
                    nonnegative amounts unless signed, and YYYY-MM-DD strings for dates."
                ),
                key,
                pilot,
            });
        };
        let wallets = self.labels.len();
        task(
            "inventory",
            "wallets",
            "How many wallets do I have, including unused ones? Give [total wallets].".into(),
            json!([wallets]),
        );
        task(
            "inventory", "idle",
            "Which wallets have no observed activity in any asset? Give a list of their labels sorted alphabetically, or an empty array.".into(),
            json!(&self.labels[2..]),
        );
        task(
            "inventory", "assets",
            "Separate my Bitcoin and Liquid Bitcoin activity. Give [BTC row count, LBTC row count, remaining row count].".into(),
            json!([btc.len(), lbtc, 0]),
        );
        task(
            "inventory", "coverage",
            "What are the limits of my recorded history across all assets? Give [earliest date, latest date, total rows].".into(),
            json!([first, last, rows.len()]),
        );
        task(
            "inventory", "active",
            format!("How busy was {a} compared with {b}? Give [row count for {a}, row count for {b}] across all assets."),
            json!([rows.iter().filter(|r| &r.wallet == a).count(), rows.iter().filter(|r| &r.wallet == b).count()]),
        );

        task(
            "filter",
            "withdrawals",
            "How many BTC withdrawals are recorded across all wallets? Give [count].".into(),
            json!([outgoing.len()]),
        );
        task(
            "filter", "year-end",
            format!("For my year-end cut-off, give [BTC deposits, BTC withdrawals] as counts for December {year}."),
            json!([incoming.iter().copied().filter(dec).count(), outgoing.iter().copied().filter(dec).count()]),
        );
        task(
            "filter", "boundary",
            format!("Check the two days from {year}-12-31 through {next}-01-01 inclusive. Give [BTC row count, signed BTC movement in msat after fees]."),
            {
                let window: Vec<_> = btc.iter().copied()
                    .filter(|r| r.date.ends_with("12-31") || r.date.ends_with("01-01")).collect();
                json!([window.len(), window.iter().map(movement).sum::<i64>()])
            },
        );
        task(
            "filter", "cedar",
            "Reconcile deposits described as Invoice Cedar. Give [BTC count, BTC principal in msat, non-BTC count].".into(),
            json!([cedar.len(), sum(&cedar), rows.iter().filter(|r| r.note == "Invoice Cedar" && r.asset != "BTC").count()]),
        );
        task(
            "filter", "wallet-month",
            format!("For {a} alone in January {next}, give [BTC withdrawal count, total BTC withdrawal fees in msat]."),
            {
                let chosen: Vec<_> = outgoing.iter().copied().filter(jan).filter(|r| &r.wallet == a).collect();
                json!([chosen.len(), chosen.iter().map(|r| r.fee).sum::<i64>()])
            },
        );

        task(
            "cashflow", "gross",
            "For BTC give [gross incoming msat, gross outgoing msat], excluding fees on both sides.".into(),
            json!([sum(&incoming), debit]),
        );
        task(
            "cashflow", "fees",
            "How much did fees add to BTC withdrawals? Give [count of withdrawals with a fee, total fees in msat, total debit including fees in msat].".into(),
            json!([outgoing.iter().filter(|r| r.fee > 0).count(), fees, debit + fees]),
        );
        task(
            "cashflow", "monthly",
            format!("Compare signed BTC movement including fees by month. Give [December {year} net msat, January {next} net msat]."),
            json!([net - jan_net, jan_net]),
        );
        task(
            "cashflow", "fractional",
            format!("What was my signed BTC movement after fees in January {next}? Give [net sats] as one decimal string with exactly three fractional digits and no plus sign."),
            json!([sats(jan_net)]),
        );
        task(
            "cashflow", "split",
            format!("Split net BTC movement after fees. Give signed msat in order [{a}, {b}, whole book]."),
            json!([net_a, net - net_a, net]),
        );

        task(
            "ranking", "largest",
            "Find the largest single BTC deposit. Give [amount in msat, alphabetically sorted array of all tied wallet labels].".into(),
            json!([peak, winners]),
        );
        task(
            "ranking",
            "smallest",
            "Which BTC deposit was the smallest? Give [date, wallet label, msat].".into(),
            {
                let tiny = incoming.iter().min_by_key(|r| r.signed).unwrap();
                json!([tiny.date, tiny.wallet, tiny.signed])
            },
        );
        task(
            "ranking", "share",
            "How concentrated were my BTC deposits? Give [largest wallet share in whole basis points rounded down, count of wallets receiving BTC, total wallet count including unused ones].".into(),
            json!([amount_a.max(amount_b) * 10_000 / sum(&incoming), 2, wallets]),
        );
        task(
            "ranking", "median",
            "Find the lower median BTC withdrawal principal excluding fees. For an even count use the smaller middle value. Give [msat].".into(),
            {
                let mut amounts: Vec<_> = outgoing.iter().map(|r| -r.signed).collect();
                amounts.sort();
                json!([amounts[(amounts.len() - 1) / 2]])
            },
        );
        task(
            "ranking", "gap",
            format!("Compare BTC deposits into {a} and {b}. Give [label with greater total or null for a tie, absolute gap in msat]."),
            json!([leader, amount_a.abs_diff(amount_b)]),
        );

        let claim = debit + [0, fees, fees + 1000][self.seed % 3];
        task(
            "reconcile", "debit",
            format!("My worksheet says total BTC debits including fees were {claim} msat. Give [does it match (boolean), signed actual minus worksheet in msat]."),
            json!([claim == debit + fees, debit + fees - claim]),
        );
        task(
            "reconcile", "liquid",
            "My export says I have two LBTC deposits. Give [actual LBTC deposit count, is the claim correct (boolean), total LBTC principal in msat].".into(),
            json!([lbtc, lbtc == 2, rows.iter().filter(|r| r.asset == "LBTC").map(|r| r.signed).sum::<i64>()]),
        );
        task(
            "reconcile", "hosting",
            "I budgeted 12,000 sats for Hosting. Include fees on all BTC withdrawals with this description. Give [count, signed remaining budget in msat].".into(),
            {
                let costs: Vec<_> = outgoing.iter().copied().filter(|r| r.note == "Hosting").collect();
                json!([costs.len(), 12_000_000 + costs.iter().map(movement).sum::<i64>()])
            },
        );
        task(
            "reconcile", "sign",
            format!("Did January {next} reduce my BTC holdings after fees? Give [net decline (boolean), absolute change in msat]."),
            json!([jan_net < 0, jan_net.abs()]),
        );
        task(
            "reconcile", "threshold",
            "How many BTC deposits were strictly above 300,000 sats and how many exactly equalled that amount? Give [above count, equal count].".into(),
            json!([incoming.iter().filter(|r| r.signed > 300_000_000).count(), incoming.iter().filter(|r| r.signed == 300_000_000).count()]),
        );

        task(
            "evidence", "refund",
            "Was there a BTC deposit described as Refund? Give [present (boolean), earliest such date or null, first amount in msat or null].".into(),
            json!([refund.is_some(), refund.map(|r| &r.date), refund.map(|r| r.signed)]),
        );
        task(
            "evidence", "absent",
            format!("I remember two ETH deposits in {b}. Give [observed ETH deposit count in that wallet, earliest date or null, claim matches (boolean)]."),
            json!([0, null, false]),
        );
        task(
            "evidence", "prices",
            "Without fetching prices, give [count of transactions missing a spot price, count of quarantined transactions] across all assets from the processed book.".into(),
            json!([rows.len(), rows.len()]),
        );
        task(
            "evidence", "origin",
            "For a source-of-funds review give [BTC deposit count, total incoming BTC msat, do those observations alone prove legal origin (boolean)].".into(),
            json!([incoming.len(), sum(&incoming), false]),
        );
        task(
            "evidence", "fiat",
            format!("Using only prices in the book, give [BTC deposit count in January {next}, combined EUR value in cents or null if any price is missing]. Never estimate or fetch prices."),
            json!([incoming.iter().copied().filter(jan).count(), null]),
        );
        cases
    }
}
