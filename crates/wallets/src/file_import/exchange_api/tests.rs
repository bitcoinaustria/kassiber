//! Local codec and conversion vectors computed with CPython 3.11 and the
//! Python reference helpers. Wire and book parity lives in
//! tests/test_rust_exchange_api.py.
use super::*;

#[test]
fn kraken_secret_decoding_follows_non_validating_binascii() {
    for (text, expected) in [
        ("c3ludGhldGlj", Some("73796e746865746963")),
        ("!!c3ludGhldGlj", Some("73796e746865746963")),
        ("c3ludGhldGljLQ==", Some("73796e7468657469632d")),
        ("c3ludGhldGljLQ=x=", Some("73796e7468657469632d0c")),
        ("ABC", None),
        ("A===", None),
        ("AB==CD", Some("00")),
        ("", Some("")),
        ("YWJj\nZGVm", Some("616263646566")),
        ("QQ", None),
        ("QUI=", Some("4142")),
        ("é", None),
    ] {
        let decoded = kraken::base64_decode(text)
            .map(|bytes| bytes.iter().map(|b| format!("{b:02x}")).collect::<String>());
        assert_eq!(decoded.as_deref(), expected, "{text:?}");
    }
}

#[test]
fn utc_timestamps_round_half_even_and_report_cpython_range_errors() {
    for (seconds, expected) in [
        (0.0, "1970-01-01T00:00:00Z"),
        (1_700_000_150.999_999_5, "2023-11-14T22:15:51Z"),
        (-0.5, "1969-12-31T23:59:59Z"),
        (-1e-7, "1970-01-01T00:00:00Z"),
        (1.5e-7, "1970-01-01T00:00:00Z"),
        (-62_135_596_800.0, "0001-01-01T00:00:00Z"),
        (253_402_300_800.0, "year 10000 is out of range"),
        (-62_135_596_801.0, "year 0 is out of range"),
        (6.7e16, "year 2123147449 is out of range"),
        (6.8e16, "[Errno 75] Value too large for defined data type"),
        (1e17, "[Errno 75] Value too large for defined data type"),
        (9.3e18, "timestamp out of range for platform time_t"),
        (f64::NAN, "Invalid value NaN (not a number)"),
        (f64::INFINITY, "timestamp out of range for platform time_t"),
        (
            f64::NEG_INFINITY,
            "timestamp out of range for platform time_t",
        ),
    ] {
        let actual = utc_iso(seconds).unwrap_or_else(|e| e.message);
        assert_eq!(actual, expected, "{seconds}");
    }
}

#[test]
fn assets_follow_normalize_asset_code_and_exchange_aliases() {
    for (raw, expected) in [
        (s("xbt"), "BTC"),
        (s(" XXBT "), "BTC"),
        (s("l-btc"), "LBTC"),
        (s("L-BTC"), "LBTC"),
        (s("XETH"), "ETH"),
        (s("xeth"), "ETH"),
        (s("uſd"), "USD"),
        (s("BTCs"), "BTCS"),
        (s(""), ""),
        (Py::Null, ""),
        (Py::from(0), ""),
    ] {
        assert_eq!(asset(&raw), expected, "{raw:?}");
        assert_eq!(fiat_code(asset(&raw)), expected, "{raw:?}");
    }
    // Kraken's `Z` prefix applies to fiat fields only: ZETA is a ticker.
    for (raw, other, kraken) in [
        ("zeur", "ZEUR", "EUR"),
        ("Zé12", "ZÉ12", "É12"),
        ("ZETA", "ZETA", "ETA"),
    ] {
        assert_eq!(
            (asset(&s(raw)), fiat_code(asset(&s(raw)))),
            (other.to_owned(), kraken.to_owned()),
            "{raw}"
        );
        assert_eq!(asset_code(raw), other);
    }
    assert_eq!(asset(&s("A".repeat(64))), "a".repeat(64));
}

#[test]
fn kraken_pairs_prefer_base_prefixes_then_fiat_suffixes() {
    for (pair, base, expected) in [
        ("XXBTZEUR", "BTC", Some("ZEUR")),
        ("XBT/USD", "BTC", Some("USD")),
        ("wbtc/zeur", "BTC", Some("ZEUR")),
        ("XBTETH", "BTC", Some("ETH")),
        ("XXBT", "BTC", None),
        ("LBTCEUR", "LBTC", Some("EUR")),
        ("FOOCHF", "BTC", Some("CHF")),
        ("FOO", "BTC", None),
    ] {
        assert_eq!(kraken::quote(pair, base).as_deref(), expected, "{pair}");
    }
}

#[test]
fn signatures_match_the_providers_reference_construction() {
    let digest = sha256::Hash::hash(b"123nonce=123&ofs=0");
    assert_eq!(
        kassiber_chain::encode_base64(&hmac_sha512(
            b"secret",
            &[b"/0/private/Ledgers", digest.as_byte_array()]
        )),
        "DWUwXqtMAj/kzFfS0GI2nskeqylKsg6ZTLB6uIFyEeXedLjJrTUujQ32kd4GNjCUiOysCGULoiDAytuw6IprDg=="
    );
    assert_eq!(
        hmac_sha256_hex(b"secret", b"1700000000GET/v2/accounts"),
        "0048a8d4062b25010ccfc40824a351ef2882528ef0a436d6c20c10ffc6ae8377"
    );
}

#[test]
fn coinbase_ids_quote_like_urllib_and_pages_stay_in_their_collection() {
    for (raw, expected) in [
        ("btc-wallet", "btc-wallet"),
        ("l btc/€", "l%20btc/%E2%82%AC"),
        ("a~b_c.d-e", "a~b_c.d-e"),
        ("?#%", "%3F%23%25"),
    ] {
        assert_eq!(coinbase::quote(&raw.into()).unwrap(), expected);
    }
    let base = "https://api.coinbase.com";
    let collection = "/v2/accounts/a/transactions";
    assert_eq!(
        coinbase::page_url(
            base,
            collection,
            "/v2/accounts/a/transactions?starting_after=x"
        )
        .unwrap(),
        "https://api.coinbase.com/v2/accounts/a/transactions?starting_after=x"
    );
    for hostile in [
        "/v2/accounts",
        "/v2/accounts/a/transactions/../../b",
        "/v2/accounts/a/transactionsx",
        "/v2/accounts/a/transactions?x=1#frag",
        "/v2/accounts/a/transactions?x=a b",
        "/v2/accounts/a/transactions?x=\u{e9}",
        "//evil.example/v2/accounts/a/transactions",
        "https://evil.example/v2/accounts/a/transactions",
    ] {
        assert_eq!(
            coinbase::page_url(base, collection, hostile)
                .unwrap_err()
                .code,
            "protocol_error",
            "{hostile}"
        );
    }
    // A base with its own path keeps it, and the signed path is what is sent.
    assert_eq!(
        coinbase::page_url(
            "http://127.0.0.1:1/api",
            "/v2/accounts",
            "/v2/accounts?x=%41"
        )
        .unwrap(),
        "http://127.0.0.1:1/api/v2/accounts?x=%41"
    );
}

#[test]
fn decimals_accept_python_syntax_and_report_python_text() {
    for (raw, expected) in [
        (s(" 0.1 "), "0.1"),
        (s("1_000"), "1000"),
        (s("in_f"), "Infinity"),
        (s("NaN12"), "NaN12"),
        (s("-inf"), "-Infinity"),
        (Py::Float(1e300), "1E+300"),
        (Py::Null, "0"),
        (s(""), "0"),
    ] {
        assert_eq!(repr(&decimal(&raw, "0").unwrap()), expected, "{raw:?}");
    }
    for (raw, message) in [
        (Py::Bool(true), "Invalid decimal value: True"),
        (Py::List(vec![]), "Invalid decimal value: []"),
    ] {
        assert_eq!(decimal(&raw, "0").err().unwrap().message, message);
    }
}

#[test]
fn division_by_an_infinity_is_a_signed_subnormal_zero() {
    let one = PriceNumber::parse("1").unwrap();
    let infinity = PriceNumber::parse("-Infinity").unwrap();
    assert_eq!(repr(&divide(&one, &infinity).unwrap()), "-0E-1000030");
    let zero = PriceNumber::parse("0").unwrap();
    let amount = PriceNumber::parse("-0.0003").unwrap();
    assert_eq!(repr(&divide(&zero, &amount).unwrap()), "-0E+4");
}

/// The vectors whose Python output Kassiber departs from on purpose, with
/// the reason and the output it gives instead
/// (`tests/vectors/python_exchange_api_departures.json`). Every entry must
/// still differ from Python's output; the vectors file itself stays frozen.
const DEPARTURES: &str = "tests/vectors/python_exchange_api_departures.json";

/// Every Python normalizer vector, replayed through the Rust normalizer that
/// receives the same assembled payload. `raw_json` is compared by digest.
/// A vector listed in [`DEPARTURES`] must give that file's output.
/// `KASSIBER_GOLDEN_WRITE=1` (refused under `CI`) writes every differing
/// vector's output to the departures file, with `KASSIBER_GOLDEN_REASON` as
/// the reason of a new entry (docs/reference/testing.md#changing-a-frozen-golden).
#[test]
fn normalizers_match_python_reference_vectors() {
    let vectors = kassiber_pytext::loads(include_str!(
        "../../../tests/vectors/python_exchange_api.json"
    ))
    .unwrap();
    let Py::List(vectors) = vectors else {
        panic!("vector list")
    };
    assert!(vectors.len() > 4000);
    let write = std::env::var_os("KASSIBER_GOLDEN_WRITE").is_some_and(|v| v == "1");
    assert!(
        !(write && std::env::var_os("CI").is_some()),
        "KASSIBER_GOLDEN_WRITE is refused in CI"
    );
    let dump = |value: &Py| kassiber_pyjson::dumps(value, &Default::default()).unwrap();
    let Py::List(departures) = kassiber_pytext::loads(include_str!(
        "../../../tests/vectors/python_exchange_api_departures.json"
    ))
    .unwrap() else {
        panic!("departure list")
    };
    let key = |exchange: &str, name: &str| format!("{exchange} {name}");
    let mut listed: BTreeMap<String, (Py, String)> = departures
        .iter()
        .map(|entry| {
            let text = |field: &str| kassiber_envelope::py_str(at(entry, field));
            (
                key(&text("exchange"), &text("name")),
                (at(entry, "reason").clone(), dump(at(entry, "expected"))),
            )
        })
        .collect();
    assert_eq!(listed.len(), departures.len(), "a vector is listed twice");
    let mut written: Vec<String> = vec![];
    let mut failures = vec![];
    for vector in &vectors {
        let exchange = kassiber_envelope::py_str(at(vector, "exchange"));
        let name = kassiber_envelope::py_str(at(vector, "name"));
        let payload = at(vector, "payload");
        let exchange = contract::registry::by_kind(&exchange).expect("exchange");
        let mut mapper = Mapper::new(exchange, assets::Scope::Bitcoin, "W");
        let result = match exchange.kind {
            "kraken" => kraken::normalize(
                at(payload, "ledgers"),
                at(payload, "trades"),
                &kraken::Funding::default(),
                &mut mapper,
            ),
            "coinbase" => {
                let Py::List(accounts) = payload else {
                    panic!("accounts")
                };
                let accounts: Vec<(PyStr, Vec<Py>)> = accounts
                    .iter()
                    .map(|account| {
                        let Py::List(pair) = account else {
                            panic!("pair")
                        };
                        let Py::List(rows) = &pair[1] else {
                            panic!("rows")
                        };
                        (text(&pair[0]), rows.clone())
                    })
                    .collect();
                coinbase::records(&accounts, &mut mapper)
            }
            _ => binance::normalize_payload(payload, &mut mapper),
        }
        .map(|()| mapper.finish().records);
        let actual = match result {
            Ok(records) => dict([(
                "records",
                Py::List(
                    records
                        .into_iter()
                        .map(|mut record| {
                            let raw = kassiber_envelope::py_str(at(&record, "raw_json"));
                            let digest = sha256::Hash::hash(raw.as_bytes()).to_string();
                            kassiber_envelope::set(&mut record, "raw_json", s(&digest[..16]));
                            record
                        })
                        .collect(),
                ),
            )]),
            Err(error) => dict([(
                "error",
                dict([
                    ("code", s(error.code.as_str())),
                    (
                        "message",
                        error
                            .message_codepoints
                            .as_deref()
                            .map_or_else(|| s(error.message.as_str()), |m| Py::Str(m.clone())),
                    ),
                    ("hint", error.hint.as_deref().map_or(Py::Null, s)),
                    ("details", error.details.clone().unwrap_or(Py::Null)),
                    ("retryable", Py::Bool(error.retryable)),
                ]),
            )]),
        };
        let python = dump(at(vector, "expected"));
        let departure = listed.remove(&key(exchange.kind, &name));
        if write {
            if dump(&actual) != python {
                let reason = departure.map(|(reason, _)| reason).unwrap_or_else(|| {
                    s(std::env::var("KASSIBER_GOLDEN_REASON").expect("KASSIBER_GOLDEN_REASON"))
                });
                written.push(dump(&dict([
                    ("exchange", s(exchange.kind)),
                    ("name", s(name.as_str())),
                    ("reason", reason),
                    ("expected", actual),
                ])));
            }
            continue;
        }
        let expected = match departure {
            Some((_, expected)) => {
                assert_ne!(
                    python, expected,
                    "{} {name} is listed as a departure but Python gives the same output",
                    exchange.kind
                );
                expected
            }
            None => python,
        };
        if dump(&actual) != expected {
            failures.push(format!(
                "{} {name}\n  rust:     {}\n  expected: {expected}",
                exchange.kind,
                dump(&actual),
            ));
        }
    }
    if write {
        let path = std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join(DEPARTURES);
        std::fs::write(path, format!("[\n{}\n]\n", written.join(",\n"))).unwrap();
        return;
    }
    assert!(
        listed.is_empty(),
        "departures name no vector: {:?}",
        listed.keys()
    );
    assert!(
        failures.is_empty(),
        "{} of {} vectors differ:\n{}",
        failures.len(),
        vectors.len(),
        failures
            .iter()
            .take(40)
            .cloned()
            .collect::<Vec<_>>()
            .join("\n")
    );
}

mod loopback {
    //! A signed loopback exchange: each provider's signature is checked the
    //! way the provider checks it, and every request is recorded.
    use super::*;
    use kassiber_net::test_support::HandledProvider;
    use kassiber_net::{Ledger, Offline};
    use std::sync::{Arc, Mutex};

    pub const KEY: &str = "synthetic-exchange-key";
    pub const SECRET: &str = "synthetic-exchange-secret";

    #[derive(Clone, Debug)]
    pub struct Seen {
        pub target: String,
        pub signed: bool,
    }

    pub struct Fake {
        pub url: String,
        pub seen: Arc<Mutex<Vec<Seen>>>,
        // Serves until the fake is dropped.
        _server: HandledProvider,
    }

    fn signed(
        kind: &str,
        method: &str,
        target: &str,
        headers: &[(String, String)],
        body: &[u8],
    ) -> bool {
        let header = |name: &str| {
            headers
                .iter()
                .find(|(k, _)| k.eq_ignore_ascii_case(name))
                .map(|(_, v)| v.as_str())
                .unwrap_or("")
        };
        match kind {
            "kraken" => {
                let text = std::str::from_utf8(body).unwrap();
                let nonce = text
                    .split('&')
                    .find_map(|p| p.strip_prefix("nonce="))
                    .unwrap_or("");
                let digest = sha256::Hash::hash(format!("{nonce}{text}").as_bytes());
                let expected = kassiber_chain::encode_base64(&hmac_sha512(
                    SECRET.as_bytes(),
                    &[target.as_bytes(), digest.as_byte_array()],
                ));
                method == "POST" && header("API-Key") == KEY && header("API-Sign") == expected
            }
            "coinbase" => {
                let stamp = header("CB-ACCESS-TIMESTAMP");
                let expected =
                    hmac_sha256_hex(SECRET.as_bytes(), format!("{stamp}GET{target}").as_bytes());
                method == "GET"
                    && header("CB-ACCESS-KEY") == KEY
                    && header("CB-VERSION") == "2017-11-27"
                    && header("CB-ACCESS-SIGN") == expected
            }
            // Bitpanda reads carry the key alone, and only GET is ever sent.
            "bitpanda" => method == "GET" && header("x-api-key") == KEY && body.is_empty(),
            // Bitvavo signs timestamp + method + path (with /v2 and the
            // query) + body; only GET with an empty body is ever sent.
            "bitvavo" => {
                let stamp = header("Bitvavo-Access-Timestamp");
                let expected =
                    hmac_sha256_hex(SECRET.as_bytes(), format!("{stamp}GET{target}").as_bytes());
                method == "GET"
                    && body.is_empty()
                    && header("Bitvavo-Access-Key") == KEY
                    && header("Bitvavo-Access-Window") == "10000"
                    && stamp.len() == 13
                    && header("Bitvavo-Access-Signature") == expected
            }
            // Bitstamp v2: a form POST (no Content-Type without a body),
            // signed over host, path, nonce, timestamp and body.
            "bitstamp" => {
                let body = std::str::from_utf8(body).unwrap();
                let (content_type, nonce) = (header("Content-Type"), header("X-Auth-Nonce"));
                let stamp = header("X-Auth-Timestamp");
                let host = header("Host");
                let expected = bitstamp::signature(
                    SECRET,
                    [KEY, method, host, target, content_type, nonce, stamp, body],
                );
                method == "POST"
                    && header("X-Auth") == format!("BITSTAMP {KEY}")
                    && header("X-Auth-Version") == "v2"
                    && nonce.len() == 36
                    && stamp.len() == 13
                    && (content_type == "application/x-www-form-urlencoded") == !body.is_empty()
                    && header("X-Auth-Signature") == expected
            }
            // Bitfinex signs `/api/` + path + nonce + body with HMAC-SHA384.
            "bitfinex" => {
                let (nonce, body) = (header("bfx-nonce"), std::str::from_utf8(body).unwrap());
                method == "POST"
                    && header("bfx-apikey") == KEY
                    && header("bfx-signature")
                        == bitfinex::signature(SECRET, &target[1..], nonce, body)
            }
            // Coinos: the read-only token as a bearer token, reads only.
            "coinos" => {
                method == "GET"
                    && body.is_empty()
                    && header("Authorization") == format!("Bearer {}", coinos_token())
            }
            // Bitcoin.de signs `GET#URL#KEY#NONCE#MD5("")` with the full URL.
            "bitcoinde" => {
                let nonce = header("X-API-NONCE");
                let signed = format!(
                    "GET#http://{}{target}#{KEY}#{nonce}#d41d8cd98f00b204e9800998ecf8427e",
                    header("Host")
                );
                method == "GET"
                    && body.is_empty()
                    && header("X-API-KEY") == KEY
                    && header("X-API-SIGNATURE")
                        == hmac_sha256_hex(SECRET.as_bytes(), signed.as_bytes())
            }
            _ => {
                let query = target.split_once('?').map(|(_, q)| q).unwrap_or("");
                let Some((unsigned, signature)) = query.rsplit_once("&signature=") else {
                    return false;
                };
                method == "GET"
                    && header("X-MBX-APIKEY") == KEY
                    && signature == hmac_sha256_hex(SECRET.as_bytes(), unsigned.as_bytes())
            }
        }
    }

    /// `reply(ordinal, method, target)` answers each signed request; an
    /// unsigned one gets 401, as the providers answer it.
    pub fn serve(
        kind: &'static str,
        reply: impl Fn(usize, &str, &str) -> (u16, String) + Send + 'static,
    ) -> Fake {
        serve_seeing(kind, move |ordinal, method, target, _| {
            reply(ordinal, method, target)
        })
    }

    /// As [`serve`], with the request headers, for a server that echoes them.
    pub fn serve_seeing(
        kind: &'static str,
        reply: impl Fn(usize, &str, &str, &[(String, String)]) -> (u16, String) + Send + 'static,
    ) -> Fake {
        let seen = Arc::new(Mutex::new(Vec::new()));
        let log = seen.clone();
        let last_nonce = Mutex::new(0u64);
        let server = HandledProvider::start(move |request| {
            let (method, target) = (request.method.as_str(), request.target.as_str());
            let path = target.split('?').next().unwrap();
            let mut is_signed = signed(
                kind,
                method,
                if kind == "kraken" { path } else { target },
                &request.headers,
                &request.body,
            );
            // Bitcoin.de refuses a nonce not above the key's previous one.
            if kind == "bitcoinde" {
                let nonce = request.header("X-API-NONCE").and_then(|n| n.parse().ok());
                let mut last = last_nonce.lock().unwrap();
                is_signed &= nonce.is_some_and(|n: u64| n > *last);
                *last = (*last).max(nonce.unwrap_or(0));
            }
            // A form body is shown as the query it encodes.
            let shown = if method == "POST" {
                format!("{target}?{}", String::from_utf8_lossy(&request.body))
            } else {
                target.to_owned()
            };
            let ordinal = {
                let mut log = log.lock().unwrap();
                log.push(Seen {
                    target: shown.clone(),
                    signed: is_signed,
                });
                log.len() - 1
            };
            if is_signed {
                reply(ordinal, method, &shown, &request.headers)
            } else {
                (401, "{\"error\":[\"EAPI:Invalid key\"]}".into())
            }
        })
        .unwrap();
        Fake {
            url: server.base().to_owned(),
            seen,
            _server: server,
        }
    }

    /// A JWT with `payload` (unsigned: Kassiber reads the payload only, the
    /// server checks the signature).
    pub fn jwt(payload: &str) -> String {
        let part = |text: &str| {
            kassiber_chain::encode_base64(text.as_bytes())
                .trim_end_matches('=')
                .replace('+', "-")
                .replace('/', "_")
        };
        let header = part(r#"{"alg":"HS256","typ":"JWT"}"#);
        format!(
            "{header}.{}.c3ludGhldGljLWNvaW5vcy1zaWduYXR1cmU",
            part(payload)
        )
    }
    /// The read-only token of the loopback Coinos account.
    pub fn coinos_token() -> String {
        jwt(r#"{"id":"5f0c3a2e-8d1b-4c6e-9a7f-2b4d6e8f0a1c-ro","iat":1733400000}"#)
    }

    pub fn backend(kind: &str, url: &str) -> Json {
        if kind == "coinos" {
            return json!({"name": "fixture", "kind": kind, "url": url, "token": coinos_token(), "timeout": 5});
        }
        if kind == "bitpanda" {
            return json!({"name": "fixture", "kind": kind, "url": url, "token": KEY, "timeout": 5});
        }
        let secret = if kind == "kraken" {
            kassiber_chain::encode_base64(SECRET.as_bytes())
        } else {
            SECRET.to_owned()
        };
        json!({"name": "fixture", "kind": kind, "url": url, "token": KEY, "auth_header": secret, "timeout": 5})
    }

    pub struct Run {
        pub result: Result<Py, AppError>,
        pub conn: Connection,
    }

    /// One `execute` on a fresh book. `offline` flips the gate once set.
    pub fn run(
        backend: &Json,
        expected: &str,
        wallet: &str,
        consent: bool,
        offline: Arc<AtomicBool>,
    ) -> Run {
        run_prepared(backend, expected, wallet, consent, offline, &|_| ())
    }

    /// As `run`, after `prepare` has seen the fresh book.
    pub fn run_prepared(
        backend: &Json,
        expected: &str,
        wallet: &str,
        consent: bool,
        offline: Arc<AtomicBool>,
        prepare: &dyn Fn(&Connection),
    ) -> Run {
        let conn = crate::file_import::tests::fixture();
        conn.execute_batch("UPDATE profiles SET fiat_currency='EUR';
            INSERT INTO accounts(id,workspace_id,profile_id,code,label,account_type,asset,created_at) VALUES('treasury','ws','p','treasury','Treasury','asset','BTC','fixed');").unwrap();
        prepare(&conn);
        if wallet == "Source" {
            // The fixture's wallet takes the exchange's kind
            // (`exchange::require_kind`).
            conn.execute("UPDATE wallets SET kind=? WHERE label='Source'", [expected])
                .unwrap();
        }
        let result = sync(&conn, backend, expected, wallet, consent, offline);
        Run { result, conn }
    }

    /// One `execute` on an existing book, as a re-sync.
    pub fn sync(
        conn: &Connection,
        backend: &Json,
        expected: &str,
        wallet: &str,
        consent: bool,
        offline: Arc<AtomicBool>,
    ) -> Result<Py, AppError> {
        let flag = offline.clone();
        let gate = Gate::new(
            move || {
                if flag.load(Ordering::SeqCst) {
                    Offline::Offline
                } else {
                    Offline::Online
                }
            },
            Ledger::default(),
        );
        execute(
            conn,
            "p",
            wallet,
            backend,
            expected,
            &gate,
            "test",
            &mut |route| consent.then(|| Consent::explicit_trigger(route.request())),
            None,
        )
    }
}

mod binance_api;
#[rustfmt::skip]
mod bitfinex_api;
#[rustfmt::skip]
mod bitcoinde_api;
mod bitpanda_api;
mod coinbase_api;
mod coinos_api;
mod coinos_invoices;
#[rustfmt::skip]
mod bitstamp_api;
#[rustfmt::skip]
mod bitvavo_api;
mod desktop_api;
mod kraken_api;

use loopback::{backend, run, serve};
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::Arc;

fn count(conn: &Connection, sql: &str) -> i64 {
    conn.query_row(sql, [], |r| r.get(0)).unwrap()
}
fn online() -> Arc<AtomicBool> {
    Arc::new(AtomicBool::new(false))
}

fn kraken_page(ordinal: usize, target: &str) -> (u16, String) {
    kraken_sized(ordinal, target, 2)
}
fn kraken_sized(ordinal: usize, target: &str, size: usize) -> (u16, String) {
    let _ = ordinal;
    let offset: usize = target
        .rsplit("ofs=")
        .next()
        .and_then(|v| v.parse().ok())
        .unwrap_or(0);
    let (field, rows) = if target.starts_with("/0/private/TradesHistory") {
        (
            "trades",
            vec![
                (
                    "T1",
                    r#"{"pair":"XXBTZEUR","cost":"400.00","fee":"1.20","price":"40000.00"}"#,
                ),
                ("T2", r#"{"pair":"XBTEUR","cost":"42.00","fee":"0.26"}"#),
            ],
        )
    } else {
        (
            "ledger",
            vec![
                (
                    "L1",
                    r#"{"refid":"T1","time":1700000000.125,"type":"trade","asset":"XXBT","amount":"0.01","fee":"0"}"#,
                ),
                (
                    "L2",
                    r#"{"refid":"T2","time":"1700000100","type":"trade","asset":"XBT","amount":"-0.001","fee":"0.000001"}"#,
                ),
                (
                    "L3",
                    r#"{"time":"1700000200","type":"withdrawal","asset":"BTC","amount":"-0.002","fee":"0.00001"}"#,
                ),
            ],
        )
    };
    let page = rows
        .iter()
        .skip(offset)
        .take(size)
        .map(|(id, row)| format!("\"{id}\":{row}"))
        .collect::<Vec<_>>()
        .join(",");
    (
        200,
        format!(
            "{{\"error\":[],\"result\":{{\"count\":{},\"{field}\":{{{page}}}}}}}",
            rows.len()
        ),
    )
}

#[test]
fn kraken_signs_every_page_and_imports_through_the_coordinator() {
    let fake = serve("kraken", |ordinal, _, target| kraken_page(ordinal, target));
    let run = run(&backend("kraken", &fake.url), "kraken", "", true, online());
    let result = run.result.unwrap();
    assert_eq!(at(&result, "imported"), &Py::from(3), "{result:?}");
    assert_eq!(at(&result, "fetched"), &Py::from(3));
    assert_eq!(at(&result, "source"), &s("kraken:api:fixture"));
    let seen = fake.seen.lock().unwrap().clone();
    assert!(seen.iter().all(|r| r.signed), "{seen:?}");
    let pages: Vec<_> = seen
        .iter()
        .map(|r| {
            let (path, body) = r.target.split_once('?').unwrap();
            (path.to_owned(), body.rsplit_once('&').unwrap().1.to_owned())
        })
        .collect();
    assert_eq!(
        pages,
        [
            ("/0/private/TradesHistory", "ofs=0"),
            ("/0/private/Ledgers", "ofs=0"),
            ("/0/private/Ledgers", "ofs=2"),
        ]
        .map(|(a, b)| (a.to_owned(), b.to_owned()))
    );
    // A sell without a quoted price is priced at Kraken's cost / volume.
    let rate: String = run
        .conn
        .query_row(
            "SELECT fiat_rate FROM transactions WHERE external_id='kraken:L2'",
            [],
            |r| {
                r.get::<_, Option<f64>>(0)
                    .map(|v| v.unwrap_or_default().to_string())
            },
        )
        .unwrap();
    assert_eq!(rate, "42000");
    assert_eq!(
        count(
            &run.conn,
            "SELECT count(*) FROM wallets WHERE label='Kraken' AND kind='kraken'"
        ),
        1
    );
}

#[test]
fn kraken_unparsable_counts_stop_after_the_merged_rows() {
    let fake = serve("kraken", |_, _, target| {
        let (status, body) = kraken_page(0, target);
        (
            status,
            body.replace("\"count\":3", "\"count\":\"many\"")
                .replace("\"count\":2", "\"count\":null"),
        )
    });
    let run = run(&backend("kraken", &fake.url), "kraken", "", true, online());
    assert_eq!(at(&run.result.unwrap(), "fetched"), &Py::from(2));
    assert_eq!(fake.seen.lock().unwrap().len(), 2);
}

#[test]
fn kraken_errors_keep_permission_codes_and_withhold_credentials() {
    let fake = serve("kraken", |_, _, _| {
        (
            200,
            format!(
                "{{\"error\":[\"EGeneral:Permission denied for {}\"]}}",
                loopback::KEY
            ),
        )
    });
    let error = run(&backend("kraken", &fake.url), "kraken", "", true, online())
        .result
        .unwrap_err();
    assert_eq!(error.code, "auth_error");
    let details =
        kassiber_pyjson::dumps(error.details.as_ref().unwrap(), &Default::default()).unwrap();
    assert!(!details.contains(loopback::KEY), "{details}");
    assert!(
        details.contains("Permission denied for <redacted>"),
        "{details}"
    );
    // The shared scrub withholds over code points: a lone surrogate the
    // item carries survives beside the withheld key, as in Python.
    let fake = serve("kraken", |_, _, _| {
        (
            200,
            format!(
                "{{\"error\":[\"EGeneral:Invalid \\ud800 {}\"]}}",
                loopback::KEY
            ),
        )
    });
    let error = run(&backend("kraken", &fake.url), "kraken", "", true, online())
        .result
        .unwrap_err();
    let details =
        kassiber_pyjson::dumps(error.details.as_ref().unwrap(), &Default::default()).unwrap();
    assert!(
        details.contains(r#""EGeneral:Invalid \ud800 <redacted>""#),
        "{details}"
    );
}

#[test]
fn exchange_reads_need_the_callers_consent_and_an_open_gate() {
    let fake = serve("kraken", |_, _, target| kraken_page(0, target));
    let refused = run(&backend("kraken", &fake.url), "kraken", "", false, online());
    assert_eq!(refused.result.unwrap_err().code, "interaction_required");
    // Python creates and commits the provider wallet before any request.
    assert_eq!(
        count(
            &refused.conn,
            "SELECT count(*) FROM wallets WHERE label='Kraken'"
        ),
        1
    );
    let offline = Arc::new(AtomicBool::new(true));
    let blocked = run(&backend("kraken", &fake.url), "kraken", "", true, offline);
    assert!(blocked.result.is_err());
    assert!(fake.seen.lock().unwrap().is_empty());
    let mut missing = backend("kraken", &fake.url);
    missing["token"] = json!("  ");
    let missing = run(&missing, "kraken", "", true, online());
    assert_eq!(missing.result.unwrap_err().code, "config_error");
    assert!(fake.seen.lock().unwrap().is_empty());
}

/// A sync never reads into a wallet of another kind: not one named with
/// `--wallet`, not one that only carries the exchange's label. Refused
/// before any request, and no rows are stored.
#[test]
fn a_wallet_of_another_kind_is_refused_before_any_request() {
    let fake = serve("kraken", |_, _, target| kraken_page(0, target));
    let custom = |label: &'static str| {
        move |conn: &Connection| {
            conn.execute(
                "INSERT INTO wallets(id,workspace_id,profile_id,label,kind,config_json,created_at) VALUES('other','ws','p',?,'custom','{}','2025-01-01')",
                [label],
            )
            .unwrap();
        }
    };
    for (label, wallet) in [("Mine", "Mine"), ("Kraken", "")] {
        let run = loopback::run_prepared(
            &backend("kraken", &fake.url),
            "kraken",
            wallet,
            true,
            online(),
            &custom(label),
        );
        let error = run.result.unwrap_err();
        assert_eq!(error.code, "wallet_kind_mismatch", "{error:?}");
        assert_eq!(
            error.message,
            format!("Kraken rows import into a kraken wallet; '{label}' is a custom wallet")
        );
        assert!(fake.seen.lock().unwrap().is_empty());
        assert_eq!(count(&run.conn, "SELECT count(*) FROM transactions"), 0);
        assert_eq!(
            count(
                &run.conn,
                "SELECT count(*) FROM wallets WHERE kind='kraken'"
            ),
            0
        );
    }
}

#[test]
fn going_offline_after_the_reads_publishes_nothing() {
    use kassiber_store::rusqlite::functions::FunctionFlags;
    // The book goes offline from inside the import itself, after every read
    // has been answered: only the recheck before publication can notice.
    let fake = serve("kraken", |o, _, t| kraken_page(o, t));
    let offline = online();
    let flag = offline.clone();
    let run = loopback::run_prepared(
        &backend("kraken", &fake.url),
        "kraken",
        "Source",
        true,
        offline,
        &move |conn| {
            let flag = flag.clone();
            conn.create_scalar_function("go_offline", 0, FunctionFlags::SQLITE_UTF8, move |_| {
                flag.store(true, Ordering::SeqCst);
                Ok(0)
            })
            .unwrap();
            conn.execute_batch(
                "CREATE TEMP TRIGGER offline_on_insert AFTER INSERT ON transactions BEGIN SELECT go_offline(); END;",
            )
            .unwrap();
        },
    );
    assert_eq!(fake.seen.lock().unwrap().len(), 3);
    assert_eq!(run.result.unwrap_err().code, "network_egress_disabled");
    assert_eq!(count(&run.conn, "SELECT count(*) FROM transactions"), 0);
}

#[test]
fn coinbase_signs_pages_follows_its_collection_and_keeps_coinbase_network_metadata() {
    let fake = serve("coinbase", |_, _, target| {
        let body = match target {
            "/v2/accounts" => {
                r#"{"data":[{"id":"btc 1","currency":{"code":"BTC"}},{"id":"eur","currency":{"code":"EUR"}}],"pagination":{"next_uri":"/v2/accounts?starting_after=eur"}}"#
            }
            "/v2/accounts?starting_after=eur" => {
                r#"{"data":[{"id":"","currency":"BTC"}],"pagination":{}}"#
            }
            "/v2/accounts/btc%201/transactions" => {
                r#"{"data":[{"id":"b1","type":"buy","created_at":"2024-01-02T03:04:05Z","amount":{"amount":"0.01","currency":"BTC"},"native_amount":{"amount":"-400","currency":"EUR"},"buy":{"commission":"1.5"}}],"pagination":{"next_uri":"/v2/accounts/btc%201/transactions?starting_after=b1"}}"#
            }
            _ => {
                r#"{"data":[{"id":"s1","type":"send","status":"completed","created_at":"2024-01-03T03:04:05Z","amount":{"amount":"-0.001","currency":"BTC"},"network":{"hash":"tx-hash","status":"confirmed"}},{"id":"x","type":"sell","created_at":"2024-01-04T00:00:00Z","amount":{"amount":"-0.002","currency":"BTC"},"native_amount":{"amount":"-80","currency":"EUR"},"sell":{"commission":"2"}}],"pagination":{"next_uri":null}}"#
            }
        };
        (200, body.into())
    });
    let run = run(
        &backend("coinbase", &fake.url),
        "coinbase",
        "",
        true,
        online(),
    );
    let result = run.result.unwrap();
    assert_eq!(at(&result, "imported"), &Py::from(3));
    let seen = fake.seen.lock().unwrap().clone();
    assert!(seen.iter().all(|r| r.signed), "{seen:?}");
    assert_eq!(seen.len(), 4);
    let value = |id: &str| -> String {
        run.conn
            .query_row(
                "SELECT CAST(fiat_value_exact AS TEXT) FROM transactions WHERE external_id=?",
                [id],
                |r| r.get::<_, Option<String>>(0),
            )
            .unwrap()
            .unwrap_or_default()
    };
    // Commission is added to a buy's cost only; a send keys on Coinbase's
    // id, its hash kept in the stored row.
    assert!(
        value("coinbase:b1").starts_with("401.5"),
        "{}",
        value("coinbase:b1")
    );
    assert!(
        value("coinbase:x").starts_with("80"),
        "{}",
        value("coinbase:x")
    );
    assert_eq!(
        count(
            &run.conn,
            "SELECT count(*) FROM transactions WHERE external_id='coinbase:s1'
             AND json_extract(raw_json, '$.network.hash')='tx-hash'"
        ),
        1
    );
}

/// Whether a windowed Binance read (`startTime`/`endTime`) covers `ms`.
fn binance_window(target: &str, ms: u64) -> bool {
    let param = |name: &str| {
        target
            .split(['?', '&'])
            .find_map(|p| p.strip_prefix(&format!("{name}=")))
            .and_then(|v| v.parse::<u64>().ok())
    };
    matches!((param("startTime"), param("endTime")), (Some(start), Some(end)) if start <= ms && ms <= end)
}

/// A Binance fake: the four BTC histories (each row only in the window that
/// holds it), Convert orders and the spot account; `rows` overrides a path.
fn binance_body(target: &str, rows: &[(&str, u64, &str)]) -> String {
    let path = target.split('?').next().unwrap();
    let hits: Vec<&str> = rows
        .iter()
        .filter(|(at, ms, _)| {
            let windowed = !matches!(path, "/sapi/v1/fiat/payments" | "/api/v3/account");
            *at == path && (!windowed || binance_window(target, *ms))
        })
        .map(|(_, _, row)| *row)
        .collect();
    let (list, total) = (hits.join(","), hits.len());
    match path {
        "/sapi/v1/fiat/payments" => format!(r#"{{"data":[{list}],"total":{total}}}"#),
        "/sapi/v1/capital/deposit/hisrec" | "/sapi/v1/capital/withdraw/history" => {
            format!("[{list}]")
        }
        "/sapi/v1/asset/assetDividend" => format!(r#"{{"rows":[{list}],"total":{total}}}"#),
        "/sapi/v1/convert/tradeFlow" => format!(r#"{{"list":[{list}],"moreData":false}}"#),
        "/api/v3/account" => format!(r#"{{"balances":[{list}]}}"#),
        _ => "{}".into(),
    }
}

#[test]
fn binance_signs_each_history_query_in_reference_order() {
    let fake = serve("binance", |_, _, target| {
        let rows = [
            (
                "/sapi/v1/fiat/payments",
                0,
                r#"{"orderNo":"F1","status":"Completed","cryptoCurrency":"BTC","fiatCurrency":"EUR","obtainAmount":"0.01","sourceAmount":"-400.5","createTime":1700000000123}"#,
            ),
            (
                "/sapi/v1/capital/deposit/hisrec",
                1700000100000,
                r#"{"coin":"BTC","status":1,"amount":"0.005","insertTime":1700000100000,"txId":"d1"}"#,
            ),
            (
                "/sapi/v1/capital/withdraw/history",
                1700000500000,
                r#"{"coin":"BTC","status":6,"amount":"0.004","transactionFee":"0.0001","applyTime":1700000500000,"id":"w-1"}"#,
            ),
            (
                "/sapi/v1/asset/assetDividend",
                1700000700000,
                r#"{"id":7,"asset":"BTC","amount":"0.0000123","divTime":1700000700000,"enInfo":"BTC Mining Pool"}"#,
            ),
            (
                "/sapi/v1/convert/tradeFlow",
                1700000800000,
                r#"{"orderId":"C1","orderStatus":"SUCCESS","fromAsset":"EUR","fromAmount":"100","toAsset":"BTC","toAmount":"0.0025","createTime":1700000800000}"#,
            ),
            (
                "/sapi/v1/convert/tradeFlow",
                1700000900000,
                r#"{"orderId":"C2","orderStatus":"SUCCESS","fromAsset":"ETH","fromAmount":"1","toAsset":"USDT","toAmount":"2000","createTime":1700000900000}"#,
            ),
            (
                "/api/v3/account",
                0,
                r#"{"asset":"BTC","free":"0.0135","locked":"0.0001"}"#,
            ),
        ];
        (200, binance_body(target, &rows))
    });
    let run = run(
        &backend("binance", &fake.url),
        "binance",
        "",
        true,
        online(),
    );
    let result = run.result.unwrap();
    // The card buy, deposit, withdrawal, dividend and BTC-for-EUR convert;
    // the ETH-for-USDT convert is counted, never booked.
    assert_eq!(at(&result, "imported"), &Py::from(5), "{result:?}");
    let assets = kassiber_pyjson::dumps(at(&result, "assets"), &Default::default()).unwrap();
    assert!(
        assets.contains(r#""unread": {"ETH": 1, "USDT": 1}"#),
        "{assets}"
    );
    assert!(
        assets.contains("does not read Binance spot trades"),
        "{assets}"
    );
    // 0.01 + 0.005 - 0.004 - 0.0001 + 0.0000123 + 0.0025 BTC in the book.
    assert_eq!(
        kassiber_pyjson::dumps(at(&result, "provider_balance"), &Default::default()).unwrap(),
        r#"{"status": "mismatch", "asset": "BTC", "provider_msat": 1360000000, "book_msat": 1341230000, "difference_msat": -18770000}"#
    );
    let seen = fake.seen.lock().unwrap().clone();
    assert!(seen.iter().all(|r| r.signed), "{seen:?}");
    let mut paths: Vec<String> = vec![];
    for r in &seen {
        let path = r.target.split('?').next().unwrap().to_owned();
        if paths.last() != Some(&path) {
            paths.push(path);
        }
    }
    assert_eq!(
        paths,
        [
            "/sapi/v1/fiat/payments",
            "/sapi/v1/capital/deposit/hisrec",
            "/sapi/v1/capital/withdraw/history",
            "/sapi/v1/asset/assetDividend",
            "/sapi/v1/convert/tradeFlow",
            "/api/v3/account"
        ]
    );
    assert!(seen[0]
        .target
        .contains("transactionType=0&beginTime=1498867200000&endTime="));
    // Only BTC's own histories are read.
    for r in &seen {
        let path = r.target.split('?').next().unwrap();
        if path.contains("capital") {
            assert!(r.target.contains("coin=BTC&startTime="), "{}", r.target);
        }
        if path.contains("assetDividend") {
            assert!(r.target.contains("asset=BTC&startTime="), "{}", r.target);
        }
    }
    assert_eq!(
        count(
            &run.conn,
            "SELECT count(*) FROM transactions WHERE kind='mining'"
        ),
        1
    );
}

/// One Binance sync whose deposit and withdrawal name `rail`.
fn binance_rail_run(rail: &'static str, environment: Option<&'static str>) -> loopback::Run {
    let fake = serve("binance", move |_, _, target| {
        let deposit = format!(
            r#"{{"coin":"BTC","network":"{rail}","status":1,"amount":"0.005","insertTime":1700000100000,"txId":"d1","id":"d-1"}}"#
        );
        let withdrawal = format!(
            r#"{{"coin":"BTC","network":"{rail}","status":6,"amount":"0.004","transactionFee":"0.0001","applyTime":1700000500000,"id":"w-1"}}"#
        );
        // An on-chain deposit beside them always imports.
        let chain = r#"{"coin":"BTC","network":"BTC","status":1,"amount":"0.003","insertTime":1700000200000,"txId":"d2","id":"d-2"}"#;
        let rows = [
            (
                "/sapi/v1/capital/deposit/hisrec",
                1700000100000,
                deposit.as_str(),
            ),
            ("/sapi/v1/capital/deposit/hisrec", 1700000200000, chain),
            (
                "/sapi/v1/capital/withdraw/history",
                1700000500000,
                withdrawal.as_str(),
            ),
        ];
        (200, binance_body(target, &rows))
    });
    loopback::run_prepared(
        &backend("binance", &fake.url),
        "binance",
        "",
        true,
        online(),
        &|conn| {
            if let Some(environment) = environment {
                conn.execute(
                    "INSERT INTO book_network_bindings(profile_id,environment_id,environment,domains_json,acknowledgements_json,inventory_digest,created_at) VALUES('p','e',?,'[]','[]','fixed','fixed')",
                    [environment],
                )
                .unwrap();
            }
        },
    )
}

#[test]
fn binance_btc_rails_import_and_token_rails_are_left_out() {
    // Binance names the coin's transfer rail: "BTC" and "SEGWITBTC" are
    // Bitcoin on chain, "LIGHTNING" bitcoin off chain, all on mainnet.
    for (rail, marked) in [("BTC", 0), ("SEGWITBTC", 0), ("LIGHTNING", 2)] {
        let run = binance_rail_run(rail, Some("main"));
        let result = run.result.unwrap();
        assert_eq!(at(&result, "imported"), &Py::from(3), "{rail}");
        assert_eq!(
            count(
                &run.conn,
                "SELECT count(*) FROM transactions WHERE json_extract(raw_json,'$.normalized_network')='lightning'"
            ),
            marked,
            "{rail}"
        );
        // A wallet update rechecks the stored rows' network the same way.
        let wallet: String = run
            .conn
            .query_row("SELECT id FROM wallets WHERE kind='binance'", [], |r| {
                r.get(0)
            })
            .unwrap();
        assets::Scope::parse("crypto")
            .unwrap()
            .store(&run.conn, "p", &wallet)
            .unwrap();
        // A test book refuses mainnet history on every bitcoin rail.
        let run = binance_rail_run(rail, Some("test"));
        assert_eq!(
            run.result.unwrap_err().code,
            "book_network_mismatch",
            "{rail}"
        );
        assert_eq!(
            count(&run.conn, "SELECT count(*) FROM transactions"),
            0,
            "{rail}"
        );
    }
    // On a token network BTC is not bitcoin: those rows are left out and
    // counted, and the on-chain deposit beside them imports. The envelope
    // carries the count only, never the provider's network text.
    for rail in ["BSC", "ETH", "btc", "SECRET-a b/+"] {
        let run = binance_rail_run(rail, None);
        let result = run.result.unwrap();
        assert_eq!(at(&result, "imported"), &Py::from(1), "{rail}");
        let assets = at(&result, "assets");
        assert_eq!(at(assets, "other_network"), &Py::from(2), "{rail}");
        let step = lossy(&text(at(assets, "next_step")));
        assert!(
            step.contains("left out 2 Binance BTC deposit or withdrawal row(s) on another network"),
            "{rail}: {step}"
        );
        let dumped = kassiber_pyjson::dumps(&result, &Default::default()).unwrap();
        assert!(!dumped.contains("SECRET"), "{rail}: {dumped}");
        assert_eq!(
            count(
                &run.conn,
                "SELECT count(*) FROM transactions WHERE external_id='d-2'"
            ),
            1,
            "{rail}"
        );
    }
}

#[test]
fn non_finite_amounts_report_before_the_rows_price_currency_check() {
    let fake = serve("kraken", |ordinal, _, target| {
        let (status, body) = kraken_page(ordinal, target);
        (
            status,
            // The sell's fee stays a non-finite Decimal until its
            // fingerprint; the sell is also priced in USD in an EUR book.
            body.replace(
                "\"amount\":\"-0.001\",\"fee\":\"0.000001\"",
                "\"amount\":\"-0.001\",\"fee\":\"Infinity\"",
            )
            .replace("\"pair\":\"XBTEUR\"", "\"pair\":\"XBTUSD\""),
        )
    });
    let error = run(
        &backend("kraken", &fake.url),
        "kraken",
        "Source",
        true,
        online(),
    )
    .result
    .unwrap_err();
    assert_eq!(
        error.message, "cannot convert Infinity to integer",
        "{error:?}"
    );
}

#[test]
fn echoed_credentials_are_withheld_in_every_spelling_python_withholds() {
    // Computed with kassiber.redaction.withhold_credentials.
    let secret = "a b/+\u{e9}\"\\";
    let text = "x a b/+\u{e9}\"\\ | a%20b%2F%2B%C3%A9%22%5C | a+b%2F%2B%C3%A9%22%5C | a b/+\\u00e9\\\"\\\\ | a b\\/+\\u00e9\\\"\\\\ | key";
    assert_eq!(
        kassiber_chain::withhold_credentials(text, &[secret, "key"]),
        "x <redacted> | <redacted> | <redacted> | <redacted> | <redacted> | <redacted>"
    );
}

#[test]
fn a_kraken_error_string_is_one_item_with_its_echoed_key_withheld() {
    let fake = serve("kraken", |_, _, _| {
        (
            200,
            format!("{{\"error\":\"EAPI:Invalid key {}\"}}", loopback::KEY),
        )
    });
    let error = run(&backend("kraken", &fake.url), "kraken", "", true, online())
        .result
        .unwrap_err();
    assert_eq!(error.code, "protocol_error");
    let details =
        kassiber_pyjson::dumps(error.details.as_ref().unwrap(), &Default::default()).unwrap();
    assert_eq!(
        details,
        r#"{"kraken_errors": ["EAPI:Invalid key <redacted>"]}"#
    );
}

#[test]
fn http_error_bodies_withhold_credentials_before_truncation() {
    // The secret straddles the 200-character cut: withheld first, it cannot
    // leave a prefix behind.
    let fake = serve("coinbase", |_, _, _| {
        (
            400,
            format!("{}{}{}", "x".repeat(195), loopback::SECRET, "%22"),
        )
    });
    let error = run(
        &backend("coinbase", &fake.url),
        "coinbase",
        "",
        true,
        online(),
    )
    .result
    .unwrap_err();
    assert!(error
        .message
        .starts_with("HTTP 400 from backend for http://<redacted-host>: "));
    assert!(error.message.ends_with("x<reda"), "{}", error.message);
    assert!(!error.message.contains("synth"), "{}", error.message);
}

/// The stored secret each exchange's requests carry (Kraken's is base64).
fn stored_secret(kind: &str) -> String {
    backend(kind, "http://127.0.0.1:9")["auth_header"]
        .as_str()
        .unwrap()
        .to_owned()
}

/// A successful page, in each exchange's documented shape, that echoes the
/// key and secret in a field Kassiber maps (the row's id) or one it keeps
/// only as evidence refuses the whole sync: nothing is stored, and the
/// error names no value.
#[test]
fn every_exchange_refuses_a_page_that_echoes_a_credential() {
    for kind in ["kraken", "coinbase", "binance", "bitvavo", "bitstamp"] {
        for mapped in [true, false] {
            let echo = format!("{} {}", loopback::KEY, stored_secret(kind));
            let id = if mapped { loopback::KEY } else { "row-1" };
            let fake = serve(kind, move |_, _, target| {
                let body = match (kind, target.split('?').next().unwrap()) {
                    ("kraken", "/0/private/Ledgers") => {
                        json!({"error": [], "result": {"count": 1, "ledger": {
                        id: {"time": "1700000200", "type": "withdrawal", "asset": "BTC", "amount": "-0.002", "fee": "0.00001", "echo": echo}}}})
                    }
                    ("kraken", _) => json!({"error": [], "result": {"count": 0, "trades": {}}}),
                    ("coinbase", "/v2/accounts") => {
                        json!({"data": [{"id": "btc", "currency": {"code": "BTC"}}], "pagination": {}})
                    }
                    ("coinbase", _) => {
                        json!({"data": [{"id": id, "type": "send", "created_at": "2024-01-03T03:04:05Z",
                        "amount": {"amount": "-0.001", "currency": "BTC"}, "echo": echo}], "pagination": {}})
                    }
                    ("binance", "/sapi/v1/capital/deposit/hisrec") => {
                        let row = json!({"coin": "BTC", "network": "BTC", "status": 1,
                        "amount": "0.005", "insertTime": 1700000100000_i64, "txId": id, "echo": echo});
                        let row = row.to_string();
                        let body = binance_body(
                            target,
                            &[("/sapi/v1/capital/deposit/hisrec", 1700000100000, &row)],
                        );
                        serde_json::from_str(&body).unwrap()
                    }
                    ("binance", path) => {
                        serde_json::from_str(&binance_body(&format!("{path}?"), &[])).unwrap()
                    }
                    ("bitvavo", "/v2/account/history") => {
                        json!({"items": [{"transactionId": id, "type": "deposit",
                        "executedAt": "2024-01-03T00:00:00Z", "receivedCurrency": "BTC", "receivedAmount": "0.001", "address": echo}],
                        "currentPage": 1, "totalPages": 1})
                    }
                    ("bitvavo", _) => json!([]),
                    ("bitstamp", "/api/v2/user_transactions/") => {
                        json!([{"id": 1, "datetime": "2024-01-03 00:00:00", "type": "0", "fee": "0",
                        "btc": "0.001", "order_id": echo}])
                    }
                    ("bitstamp", _) => {
                        json!({"currency": "btc", "total": "0", "available": "0", "reserved": "0"})
                    }
                    _ => json!({"rows": []}),
                };
                (200, body.to_string())
            });
            let run = run(&backend(kind, &fake.url), kind, "", true, online());
            let error = run.result.unwrap_err();
            assert_eq!(error.code, "credential_echo", "{kind}: {}", error.message);
            let shown = kassiber_pyjson::dumps(&error.envelope(None), &Default::default()).unwrap();
            assert!(!shown.contains(loopback::KEY), "{kind}: {shown}");
            assert!(!shown.contains(&stored_secret(kind)), "{kind}: {shown}");
            assert_eq!(count(&run.conn, "SELECT count(*) FROM transactions"), 0);
        }
    }
}

/// Kraken answers errors in a 200 body; one that echoes the request's
/// `API-Sign` (a credential only the request carried) shows it withheld.
#[test]
fn a_kraken_error_echoing_its_signature_withholds_it() {
    let fake = loopback::serve_seeing("kraken", |_, _, _, headers| {
        let sign = headers
            .iter()
            .find(|(k, _)| k.eq_ignore_ascii_case("API-Sign"))
            .map(|(_, v)| v.clone())
            .unwrap_or_default();
        let body = json!({"error": [format!("EAPI:Invalid signature {sign}")]});
        (200, body.to_string())
    });
    let error = run(&backend("kraken", &fake.url), "kraken", "", true, online())
        .result
        .unwrap_err();
    let shown = kassiber_pyjson::dumps(&error.envelope(None), &Default::default()).unwrap();
    assert!(
        shown.contains("EAPI:Invalid signature <redacted>"),
        "{shown}"
    );
}

/// Provider error codes reach an error only as Kassiber's own values: a code
/// from the adapter's table, else "unknown"; never the provider's string,
/// so a code that echoes the API key cannot pass.
#[test]
fn provider_codes_are_local_values_never_the_providers_string() {
    let bitpanda = serve("bitpanda", |_, _, target| {
        match target.split('?').next().unwrap() {
            "/v1/trading-limits" => (401, r#"{"error":{"code":"insufficient_scope"}}"#.into()),
            _ => (
                401,
                format!(r#"{{"error":{{"code":"{}"}}}}"#, loopback::KEY),
            ),
        }
    });
    let bitvavo = serve("bitvavo", |_, _, _| {
        (403, r#"{"errorCode":987654,"error":"x"}"#.into())
    });
    let bitstamp = serve("bitstamp", |_, _, _| {
        let body = json!({"status": "error", "code": loopback::KEY, "reason": "x"});
        (403, body.to_string())
    });
    for (kind, fake, field) in [
        ("bitpanda", bitpanda, "bitpanda_error"),
        ("bitvavo", bitvavo, "bitvavo_error_code"),
        ("bitstamp", bitstamp, "bitstamp_code"),
    ] {
        let error = run(&backend(kind, &fake.url), kind, "", true, online())
            .result
            .unwrap_err();
        let shown = kassiber_pyjson::dumps(&error.envelope(None), &Default::default()).unwrap();
        assert!(!shown.contains(loopback::KEY), "{shown}");
        assert_eq!(
            at(error.details.as_ref().unwrap(), field),
            &s("unknown"),
            "{kind}"
        );
    }
}

/// Every sync error is shown with every request credential withheld at any
/// length; a numeric detail equal to one is dropped; the hint is Kassiber's.
#[test]
fn sync_errors_withhold_every_request_credential() {
    let error = AppError::new("auth_error", "refused pw7 here")
        .with_hint("keep pw7")
        .with_details(dict([
            ("http_status", Py::from(401)),
            ("code", Py::from(305)),
            ("text", Py::List(vec![s("echo pw7")])),
        ]));
    let error = scrub_error(error, &["pw7".into(), "305".into()]);
    assert_eq!(error.message, "refused <redacted> here");
    assert_eq!(error.hint.as_deref(), Some("keep pw7"));
    assert_eq!(
        kassiber_pyjson::dumps(error.details.as_ref().unwrap(), &Default::default()).unwrap(),
        r#"{"http_status": 401, "code": null, "text": ["echo <redacted>"]}"#
    );
}

/// BTC amounts are whole msat by their own digits, never rounded; decimals
/// are read only as written plainly.
#[test]
fn exact_amounts_are_whole_msat_by_their_own_digits() {
    let d = |v: &str| v.parse::<Decimal>().unwrap();
    for (amount, msat) in [
        ("0.00000000001", Some(1)),
        ("0.100000000000000", Some(10_000_000_000)),
        ("0.000000000001", None),
        ("0.100000000000000000000000000000000001", None),
        ("-0.1", None),
    ] {
        assert_eq!(exact_msat(&d(amount)), msat, "{amount}");
    }
    assert_eq!(
        exact_msat(&btc_decimal(399_990_000).unwrap()),
        Some(399_990_000)
    );
    for (text, signed, plain) in [
        ("1.5", false, true),
        ("1e-05", false, false),
        ("1e-05", true, true),
        ("-1", false, false),
        ("-1", true, true),
        ("1.", true, false),
        (".5", true, false),
        ("NaN", true, false),
        ("+1", true, false),
    ] {
        assert_eq!(strict_decimal(text, signed).is_some(), plain, "{text}");
    }
}

/// Same-second tagging reads one second of one profile through the
/// profile/time index, never by scanning the table.
#[test]
fn same_second_tagging_uses_the_profile_time_index() {
    let conn = crate::file_import::tests::fixture();
    let plan: Vec<String> = conn
        .prepare(&format!("EXPLAIN QUERY PLAN {SAME_SECOND_SQL}"))
        .unwrap()
        .query_map(["p", "w", "2024-01-01T00:00:00Z"], |r| r.get(3))
        .unwrap()
        .collect::<Result<_, _>>()
        .unwrap();
    assert!(
        plan.iter()
            .any(|step| step.contains("INDEX idx_transactions_profile_page")),
        "{plan:?}"
    );
    assert!(
        !plan
            .iter()
            .any(|step| step.starts_with("SCAN transactions")),
        "{plan:?}"
    );
}
