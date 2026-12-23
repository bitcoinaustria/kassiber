use super::*;
use crate::tests::book;

/// 2026-12-22T18:00:00Z
const NOW: i64 = 1_797_962_400;

fn need(pair: &str, since: i64) -> Need {
    Need {
        pair: pair.into(),
        since,
        transactions: 1,
    }
}
fn body(id: &str, quotes: &[(i64, &str)]) -> String {
    let prices: Vec<String> = quotes
        .iter()
        .map(|(at, usd)| format!(r#"{{"timestamp":{at},"price":{usd}}}"#))
        .collect();
    format!(
        r#"{{"coins":{{"coingecko:{id}":{{"symbol":"X","prices":[{}]}}}}}}"#,
        prices.join(",")
    )
}
/// DefiLlama in memory: each coin's prices, and what was asked.
fn fetch(coins: &[(&str, &[(i64, &str)])], needs: &[Need]) -> (Approximate, Vec<String>) {
    let mut asked = Vec::new();
    let found = read(
        &mut |_, url, _| {
            asked.push(url.to_owned());
            let rest = url.strip_prefix(CHART).unwrap();
            let (id, query) = rest.split_once('?').unwrap();
            let start: i64 = query
                .strip_prefix("start=")
                .and_then(|q| q.split('&').next())
                .unwrap()
                .parse()
                .unwrap();
            let span = start..start + SPAN * STEP;
            let quotes: Vec<_> = coins
                .iter()
                .filter(|(coin, _)| *coin == id)
                .flat_map(|(_, quotes)| quotes.iter().copied())
                .filter(|(at, _)| span.contains(at))
                .collect();
            Ok(Reply {
                status: 200,
                length: None,
                body: if quotes.is_empty() {
                    br#"{"coins":{}}"#.to_vec()
                } else {
                    body(id, &quotes).into_bytes()
                },
            })
        },
        needs,
        NOW,
    );
    (found, asked)
}
fn put(conn: &Connection, pair: &str, at: i64, rate: &str, source: &str) {
    upsert(
        conn,
        &Sample {
            pair,
            timestamp: &time::epoch(at).unwrap(),
            rate,
            source,
            fetched_at: "now",
            ..Sample::default()
        },
    )
    .unwrap();
}
fn cached(conn: &Connection, pair: &str) -> Vec<(String, String, String)> {
    conn.prepare("SELECT timestamp,rate_exact,source FROM rates_cache WHERE pair=? ORDER BY 1")
        .unwrap()
        .query_map([pair], |r| Ok((r.get(0)?, r.get(1)?, r.get(2)?)))
        .unwrap()
        .map(|row| row.unwrap())
        .collect()
}

/// The table is what keeps a wrong coin's price out: one line per code, and
/// none for a code that named different coins.
#[test]
fn every_code_means_one_coin() {
    let lines: Vec<_> = include_str!("../../../data/coin_ids.csv")
        .lines()
        .map(|line| line.split_once(',').unwrap())
        .collect();
    assert!(lines.windows(2).all(|pair| pair[0].0 < pair[1].0));
    for (code, id) in &lines {
        assert!(price_pair(&format!("{code}-EUR")), "{code}");
        assert!(
            !id.is_empty()
                && id
                    .bytes()
                    .all(|b| b.is_ascii_alphanumeric() || b"-_.".contains(&b)),
            "{id}"
        );
    }
    assert_eq!(coin_id("BEST"), Some("bitpanda-ecosystem-token"));
    for code in ["BTC", "LUNA", "LUNC", "UST", "REP", "BTT", "best", "NOPE"] {
        assert_eq!(coin_id(code), None, "{code}");
    }
}

/// No request may tell when the book first held the coin.
#[test]
fn requests_name_the_coin_and_no_date_of_the_book() {
    let (_, early) = fetch(&[], &[need("BEST-USD", 0)]);
    let (_, late) = fetch(&[], &[need("BEST-USD", NOW - DAY)]);
    assert_eq!(early, late);
    assert_eq!(early.len(), 15);
    assert!(early[0].ends_with("bitpanda-ecosystem-token?start=1483228800&span=500&period=12h"));
    // Only a euro book needs the euro rate.
    let (_, euro) = fetch(&[], &[need("BEST-EUR", 0)]);
    assert_eq!(euro.len(), 30);
}

#[test]
fn dollars_become_euro_and_never_replace_a_better_price() {
    let (_root, b) = book();
    let conn = b.connection();
    let (old, new) = (NOW - 900 * DAY, NOW - 3 * DAY);
    // 1.25 dollars per euro back then, from Bitcoin in both currencies.
    put(conn, "BTC-USD", old - DAY, "50000", "kraken-csv");
    put(conn, "BTC-EUR", old - DAY, "40000", "kraken-csv");
    // A better price shortly before the third quote.
    put(conn, "BEST-EUR", old + 2 * DAY, "9", "kraken-csv");
    let best: &[(i64, &str)] = &[
        (old - 9 * DAY, "7"),
        (old, "2.5126103234971833"),
        (old + 2 * DAY + 60, "3"),
        (old + 100 * DAY, "4"),
        (new, "1.2"),
    ];
    let (found, _) = fetch(
        &[
            ("bitpanda-ecosystem-token", best),
            // The euro token takes over where Bitcoin's prices end.
            ("euro-coin", &[(new - 60, "1.2")]),
        ],
        &[need("BEST-EUR", old - DAY), need("LUNA-EUR", 0)],
    );
    assert!(found.error.is_none(), "{:?}", found.error);
    let Value::List(rows) = store(conn, &found).unwrap() else {
        panic!()
    };
    let status = |i: usize| text(&rows[i], "status").unwrap().to_owned();
    assert_eq!(
        (status(0), status(1)),
        ("loaded".into(), "not_listed".into())
    );
    let at = |at| time::epoch(at).unwrap();
    let row = |time, rate: &str, source: &str| (at(time), rate.to_owned(), source.to_owned());
    // The fourth quote has no euro rate near it and stays out.
    assert_eq!(
        cached(conn, "BEST-EUR"),
        [
            row(old, "2.0100883", PROVIDER),
            row(old + 2 * DAY, "9", "kraken-csv"),
            row(new, "1.0000000", PROVIDER),
        ]
    );
    // A better price after it helps no transaction in between.
    put(conn, "BEST-EUR", new + 60, "1.01", "kraken-csv");
    retire(conn, "BEST-EUR").unwrap();
    assert_eq!(cached(conn, "BEST-EUR").len(), 4);
    // Kraken's prices take over where they exist by now.
    put(conn, "BEST-EUR", new - 60, "1.01", "kraken-csv");
    retire(conn, "BEST-EUR").unwrap();
    let left: Vec<_> = cached(conn, "BEST-EUR")
        .into_iter()
        .filter(|(_, _, source)| source == PROVIDER)
        .collect();
    assert_eq!(left, [row(old, "2.0100883", PROVIDER)]);
}

/// A transaction priced approximately is priced again when better prices
/// arrive, unless the owner accepted its price or it has another source.
#[test]
fn better_prices_reopen_what_was_priced_approximately() {
    let (_root, b) = book();
    let conn = b.connection();
    crate::tests::seed_need(conn);
    let price = |provider: &str, pair: &str, accepted: Option<&str>| {
        conn.execute(
            "UPDATE transactions SET fiat_rate=2,fiat_rate_exact='2',fiat_price_source='rates_cache',
             pricing_source_kind='fmv_provider',pricing_provider=?1,pricing_pair=?2,
             pricing_quality='coarse_fallback',pricing_review_accepted_price=?3",
            params![provider, pair, accepted],
        )
        .unwrap();
        retire(conn, "BEST-EUR").unwrap();
        conn.query_row("SELECT fiat_rate_exact FROM transactions", [], |r| {
            r.get::<_, Option<String>>(0)
        })
        .unwrap()
        .is_some()
    };
    assert!(!price(PROVIDER, "BEST-EUR", None));
    assert!(price(PROVIDER, "BEST-EUR", Some("2")));
    assert!(price(PROVIDER, "CRO-EUR", None));
    assert!(price("kraken-csv", "BEST-EUR", None));
}

#[test]
fn a_failure_keeps_the_coins_read_before_it() {
    let mut calls = 0;
    let found = read(
        &mut |_, url, _| {
            calls += 1;
            let first = url.contains("tether?");
            Ok(Reply {
                status: if first { 200 } else { 429 },
                length: None,
                body: body("tether", &[(NOW - DAY - calls, "1.0001")]).into_bytes(),
            })
        },
        &[need("USDT-USD", 0), need("BEST-USD", 0)],
        NOW,
    );
    assert_eq!(found.error.as_ref().unwrap().code, "rate_limited");
    assert_eq!(found.coins.len(), 1);
    assert!(!found.is_empty());
}

#[test]
fn offline_or_without_consent_nothing_is_sent() {
    use kassiber_net::{Ledger, Offline};
    for (offline, granted, code) in [
        (Offline::Online, false, "cancelled"),
        (Offline::Offline, true, "network_egress_disabled"),
    ] {
        let ledger = Ledger::default();
        let client = Client::new(Gate::new(move || offline, ledger.clone()), "test");
        let found = client.approximate(&[need("BEST-EUR", 0)], &mut |request, _| {
            granted.then(|| Consent::explicit_trigger(request))
        });
        assert_eq!(found.error.unwrap().code, code);
        assert!(ledger.snapshot(0, 100).records.is_empty());
    }
}
