use super::*;
use crate::tests::{book, seed_need, stored_zip};

const WINDOW: i64 = 1440 * 60_000_000;
/// 2026-12-22T18:00:00Z
const NOW: i64 = 1_797_962_400;
const HOUR: i64 = 3600;

fn candle(at: i64, close: &str) -> String {
    format!("{at},{close},{close},{close},{close},1.5,3\n")
}
fn need(pair: &str, since: i64) -> Need {
    Need {
        pair: pair.into(),
        since,
        transactions: 1,
    }
}

/// Kraken in memory: the archive in two parts and the public candles.
struct Kraken {
    archive: Vec<u8>,
    candles: BTreeMap<String, String>,
    asked: Vec<String>,
    fail_from: usize,
}
impl Kraken {
    fn new(files: &[(&str, &str)]) -> Self {
        Self {
            archive: stored_zip(files),
            candles: BTreeMap::new(),
            asked: Vec::new(),
            fail_from: usize::MAX,
        }
    }
    fn answer(&mut self, size_only: bool, url: &str, range: Option<(u64, u64)>) -> Result<Reply> {
        self.asked.push(url.to_owned());
        if self.asked.len() > self.fail_from {
            return Err(AppError::new("cancelled", "stop"));
        }
        let reply = |status, body: Vec<u8>| Reply {
            status,
            length: Some(body.len() as u64),
            body,
        };
        if let Some(query) = url.strip_prefix(CANDLES) {
            let body = self
                .candles
                .get(query)
                .cloned()
                .unwrap_or_else(|| r#"{"error":["EQuery:Unknown asset pair"]}"#.into());
            return Ok(reply(200, body.into_bytes()));
        }
        let half = self.archive.len() / 2;
        let part = match url.strip_prefix(ARCHIVE) {
            Some(".part00") => &self.archive[..half],
            Some(".part01") => &self.archive[half..],
            _ => return Ok(reply(404, Vec::new())),
        };
        Ok(if size_only {
            Reply {
                status: 200,
                length: Some(part.len() as u64),
                body: Vec::new(),
            }
        } else {
            let (from, to) = range.unwrap();
            reply(206, part[from as usize..=to as usize].to_vec())
        })
    }
    fn fetch(&mut self, needs: &[Need]) -> Fetched {
        read(
            &mut |size_only, url, range| self.answer(size_only, url, range),
            needs,
            NOW,
        )
    }
    fn asked_candles(&self) -> Vec<&str> {
        self.asked
            .iter()
            .filter_map(|url| url.strip_prefix(CANDLES))
            .collect()
    }
}
fn api(rows: &[(i64, &str, i64)]) -> String {
    let rows: Vec<String> = rows
        .iter()
        .map(|(at, close, trades)| {
            format!(r#"[{at},"{close}","{close}","{close}","{close}","{close}","2.0",{trades}]"#)
        })
        .collect();
    format!(
        r#"{{"error":[],"result":{{"XETHZEUR":[{}],"last":1}}}}"#,
        rows.join(",")
    )
}
fn prices(history: &History) -> Vec<(&str, &str, &str)> {
    history
        .prices
        .iter()
        .map(|p| {
            (
                p.candle.timestamp.as_str(),
                p.candle.close.as_str(),
                p.granularity,
            )
        })
        .collect()
}

#[test]
fn one_coin_reads_only_its_file_and_continues_with_public_candles() {
    let old = NOW - 90 * DAY;
    let eth = candle(old - 10 * DAY, "900") + &candle(old, "1000") + "broken\n";
    let mut kraken = Kraken::new(&[
        ("K/ETHEUR_1.csv", "x"),
        ("K/ETHEUR_60.csv", &eth),
        ("K/ETHUSD_60.csv", &candle(old, "1100")),
        ("K/XDGEUR_60.csv", &candle(old, "0.3")),
    ]);
    kraken.candles.insert(
        "?pair=ETHEUR&interval=240".into(),
        api(&[(NOW - 40 * DAY, "1200", 5), (NOW - 8 * HOUR, "1300", 5)]),
    );
    kraken.candles.insert(
        "?pair=ETHEUR&interval=60".into(),
        api(&[
            // Closes with the four-hour candle above and replaces it.
            (NOW - 5 * HOUR, "1310", 5),
            (NOW - 4 * HOUR, "1320", 0),
            (NOW - HOUR, "1330", 5),
            // Still open.
            (NOW, "9999", 5),
        ]),
    );
    let fetched = kraken.fetch(&[need("ETH-EUR", old - DAY)]);
    assert!(fetched.error.is_none(), "{:?}", fetched.error);
    let stamp = |at| time::epoch(at).unwrap();
    assert_eq!(
        prices(&fetched.histories[0]),
        [
            (stamp(old + HOUR).as_str(), "1000", "hourly"),
            (stamp(NOW - 40 * DAY + 4 * HOUR).as_str(), "1200", "coarse"),
            (stamp(NOW - 4 * HOUR).as_str(), "1310", "hourly"),
            (stamp(NOW).as_str(), "1330", "hourly"),
        ]
    );
    // Neither a date nor anything else about the book leaves with a request.
    assert_eq!(
        kraken.asked_candles(),
        ["?pair=ETHEUR&interval=240", "?pair=ETHEUR&interval=60"]
    );
}

#[test]
fn a_coin_missing_at_kraken_says_so_and_ambiguous_codes_are_never_asked() {
    let mut kraken = Kraken::new(&[
        ("LUNAEUR_60.csv", &candle(NOW - 40 * DAY, "0.0001")),
        ("XDGEUR_60.csv", &candle(NOW - DAY, "0.3")),
    ]);
    let fetched = kraken.fetch(&[
        need("DOGE-EUR", 0),
        need("LUNA-EUR", 0),
        need("NOPE-EUR", 0),
    ]);
    assert!(fetched.error.is_none(), "{:?}", fetched.error);
    let found: BTreeMap<_, _> = fetched
        .histories
        .iter()
        .map(|h| (h.pair.as_str(), (h.listed, h.prices.len())))
        .collect();
    assert_eq!(
        found,
        BTreeMap::from([
            ("DOGE-EUR", (true, 1)),
            ("LUNA-EUR", (false, 0)),
            ("NOPE-EUR", (false, 0)),
        ])
    );
    assert!(!kraken.asked_candles().iter().any(|q| q.contains("LUNA")));
    assert!(!need("LUNA-EUR", 0).available());
}

#[test]
fn a_broken_archive_or_a_withdrawn_consent_stores_no_partial_coin() {
    let row = candle(NOW - DAY, "1000");
    let mut kraken = Kraken::new(&[("ETHEUR_60.csv", &row)]);
    kraken.archive.truncate(60);
    let fetched = kraken.fetch(&[need("ETH-EUR", 0)]);
    assert!(fetched.histories.is_empty());
    assert_eq!(fetched.error.unwrap().code, "upstream_error");

    // The reader's own error type cannot hide who stopped the read.
    let mut kraken = Kraken::new(&[("ETHEUR_60.csv", &row)]);
    kraken.fail_from = 3;
    let fetched = kraken.fetch(&[need("ETH-EUR", 0)]);
    assert!(fetched.histories.is_empty());
    assert_eq!(fetched.error.unwrap().code, "cancelled");
}

#[test]
fn needs_lists_unpriced_coins_once_and_stops_when_the_cache_covers_them() {
    let (_root, b) = book();
    let conn = b.connection();
    seed_need(conn);
    conn.execute_batch(
        "INSERT INTO transactions(id,workspace_id,profile_id,wallet_id,external_id,fingerprint,occurred_at,direction,asset,amount,fee,fiat_currency,fiat_rate,kind,created_at) VALUES
         ('e0','w','p','wallet','e0','e0','2023-01-05T00:00:00Z','inbound','ETH',1,0,'EUR',1500,'buy','now'),
         ('e1','w','p','wallet','e1','e1','2024-05-02T10:30:00Z','inbound','ETH',1,0,'EUR',NULL,'reward','now'),
         ('e2','w','p','wallet','e2','e2','2024-06-02T10:30:00Z','inbound','ETH',1,0,'EUR',NULL,'reward','now'),
         ('c','w','p','wallet','c','c','2024-06-02T10:30:00Z','inbound','CHF',1,0,'EUR',NULL,'reward','now'),
         ('x','w','p','wallet','x','x','2024-06-02T10:30:00Z','inbound','SOL',1,0,'EUR',NULL,'reward','now');
         UPDATE transactions SET excluded=1 WHERE id='x';",
    )
    .unwrap();
    let list = || {
        needs(conn, "p", WINDOW, &|_, _| Ok(Default::default()))
            .unwrap()
            .into_iter()
            .map(|n| {
                (
                    n.pair.clone(),
                    n.transactions,
                    time::epoch(n.since).unwrap(),
                )
            })
            .collect::<Vec<_>>()
    };
    assert_eq!(
        list(),
        [
            ("BTC-EUR".into(), 1, "2024-04-29T12:34:56Z".into()),
            // From the coin's first transaction, which has its own price.
            ("ETH-EUR".into(), 2, "2023-01-03T00:00:00Z".into()),
        ]
    );
    let at = time::unix(time::parse("2024-05-02T09:00:00Z").unwrap());
    let mut kraken = Kraken::new(&[("ETHEUR_60.csv", &candle(at, "2800"))]);
    let fetched = kraken.fetch(&[need("ETH-EUR", 0)]);
    let before: i64 = version(conn);
    let stored = store(conn, &fetched.histories).unwrap();
    let Value::List(rows) = &stored else {
        panic!("{stored:?}")
    };
    assert_eq!(text(&rows[0], "status"), Some("loaded"));
    assert!(version(conn) > before);
    let used = cached_at_or_before(conn, "ETH-EUR", "2024-05-02T10:30:00Z")
        .unwrap()
        .unwrap();
    assert_eq!(text(&used, "rate_exact"), Some("2800"));
    assert_eq!(text(&used, "timestamp"), Some("2024-05-02T10:00:00Z"));
    // The one within a day of the stored price is covered, the other not.
    assert_eq!(list()[1].1, 1);

    // A minute candle an import brought is finer than the hour that closes with it.
    let granularity = || {
        let used = cached_at_or_before(conn, "ETH-EUR", "2024-05-02T10:30:00Z").unwrap();
        text(&used.unwrap(), "granularity").unwrap().to_owned()
    };
    assert_eq!(granularity(), "hourly");
    conn.execute(
        "UPDATE rates_cache SET granularity='minute' WHERE pair='ETH-EUR'",
        [],
    )
    .unwrap();
    store(conn, &fetched.histories).unwrap();
    assert_eq!(granularity(), "minute");

    // Half a second later is later, although it sorts first.
    conn.execute(
        "INSERT INTO rates_cache(pair,timestamp,rate,source,fetched_at) VALUES('ETH-EUR','2024-05-02T10:29:59.500000Z',7,'manual','now')",
        [],
    )
    .unwrap();
    let rate = |at: &str| {
        let used = cached_at_or_before(conn, "ETH-EUR", at).unwrap().unwrap();
        text(&used, "timestamp").unwrap().to_owned()
    };
    assert_eq!(rate("2024-05-02T10:29:59Z"), "2024-05-02T10:00:00Z");
    assert_eq!(
        rate("2024-05-02T10:29:59.700000Z"),
        "2024-05-02T10:29:59.500000Z"
    );

    // The instant decides, not how a row spells it: 09:00-02:00 is after a
    // transaction at 10:30, and 11:00+02:00 is before it.
    let spelled = |at: &str| {
        conn.execute("DELETE FROM rates_cache WHERE pair='ETH-EUR'", [])
            .unwrap();
        conn.execute(
            "INSERT INTO rates_cache(pair,timestamp,rate,source,fetched_at) VALUES('ETH-EUR',?,1,'manual','now')",
            [at],
        )
        .unwrap();
        list()[1].1
    };
    assert_eq!(spelled("2024-05-02T09:00:00-02:00"), 2);
    assert_eq!(spelled("2024-05-02T11:00:00+02:00"), 1);
}
fn version(conn: &Connection) -> i64 {
    conn.query_row(
        "SELECT coalesce(journal_input_version,0) FROM profiles WHERE id='p'",
        [],
        |r| r.get(0),
    )
    .unwrap()
}

#[test]
fn a_downloaded_archive_brings_every_coin_of_the_book_and_no_other() {
    let (_root, b) = book();
    let conn = b.connection();
    seed_need(conn);
    conn.execute_batch(
        "INSERT INTO transactions(id,workspace_id,profile_id,wallet_id,external_id,fingerprint,occurred_at,direction,asset,amount,fee,fiat_currency,kind,created_at) VALUES
         ('d','w','p','wallet','d','d','2024-05-02T10:30:00Z','inbound','DOGE',1,0,'EUR','reward','now');",
    )
    .unwrap();
    // Priced approximately before: the archive's price takes over.
    let rough = "2024-05-02T09:30:00Z";
    upsert(
        conn,
        &Sample {
            pair: "DOGE-EUR",
            timestamp: rough,
            rate: "0.2",
            source: approximate::PROVIDER,
            fetched_at: "now",
            ..Sample::default()
        },
    )
    .unwrap();
    conn.execute(
        "UPDATE transactions SET fiat_rate=0.2,fiat_rate_exact='0.2',fiat_price_source='rates_cache',
         pricing_provider=?,pricing_pair='DOGE-EUR',pricing_timestamp=? WHERE id='d'",
        [approximate::PROVIDER, rough],
    )
    .unwrap();
    let dir = tempfile::tempdir().unwrap();
    let path = dir.path().join("Kraken.zip");
    let row = candle(1_714_640_400, "0.13");
    std::fs::write(
        &path,
        stored_zip(&[
            ("XDGEUR_1.csv", &row),
            ("XDGEUR_60.csv", &row),
            ("SOLEUR_60.csv", &row),
            ("XBTEUR_60.csv", &row),
        ]),
    )
    .unwrap();
    let summary = csv::sync(conn, None, path.to_str().unwrap()).unwrap();
    let Value::List(rows) = &summary else {
        panic!("{summary:?}")
    };
    let pairs: Vec<_> = rows
        .iter()
        .map(|r| (text(r, "pair").unwrap(), text(r, "granularity").unwrap()))
        .collect();
    assert_eq!(pairs, [("BTC-EUR", "hourly"), ("DOGE-EUR", "hourly")]);
    let left: Option<String> = conn
        .query_row(
            "SELECT fiat_rate_exact FROM transactions WHERE id='d'",
            [],
            |r| r.get(0),
        )
        .unwrap();
    assert_eq!(left, None);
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
        let fetched = client.fetch(&[need("ETH-EUR", 0)], &mut |request, _| {
            granted.then(|| Consent::explicit_trigger(request))
        });
        assert_eq!(fetched.error.unwrap().code, code);
        assert!(ledger.snapshot(0, 100).records.is_empty());
    }
}
