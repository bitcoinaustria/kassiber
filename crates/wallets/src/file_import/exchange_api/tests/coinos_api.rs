//! Coinos's read-only API over a loopback fake whose `/payments` records
//! follow the server's own `debit` and `credit` (lib/payments.ts on
//! git.coinos.io; docs/reference/coinos.md). Coinos is Rust only, so these
//! tests pin the mapping itself.
use super::*;
use serde_json::Value as J;

const TX_IN: &str = "1111111111111111111111111111111111111111111111111111111111111111";
const TX_OUT: &str = "2222222222222222222222222222222222222222222222222222222222222222";
const LIQUID_IN: &str = "3333333333333333333333333333333333333333333333333333333333333333";
const LIQUID_OUT: &str = "4444444444444444444444444444444444444444444444444444444444444444";
/// Settled Lightning payments of the regtest history (below): their
/// invoices and preimages name the payment hashes they settled.
const RECEIPT: &str = "c7efc6de-9d6e-47fc-aaea-731349af8a9a";
const RECEIPT_HASH: &str = "f694e24d3dc7459c3bb67f74d1b4143ba03863704ceacf7bea8390e0b88291e1";
const SEND: &str = "39ce3ecf-999e-427a-8780-5b8724ee773d";
const SEND_HASH: &str = "b6abea7e3cab7821adca329c15898da1e00ae1496c30460c78735189214d7977";
const OFFER: &str = "51191893-801d-4c9c-a7fd-5526471e1490";
const OFFER_HASH: &str = "6c56f01714a5233244d8194c7562ef38a5e9ce6efd0ff39f7232bfd62e7f0f47";
/// An in-flight payment's invoice, never read.
const PAID_INVOICE: &str = "lnbcrt15u1pnpaidinvoiceabc";
const COUNTERPARTY: &str = "a1b2c3d4-0000-4000-8000-00000000c0c0";
const ADDRESS: &str = "bcrt1qw508d6qejxtdg4y5r3zarvary0c5xw7kygt080";
const LIQUID_ADDRESS: &str = "el1qqfakeliquidaddress0000000000000000000000";
const AID: &str = "5f0c3a2e-8d1b-4c6e-9a7f-2b4d6e8f0a1c";

/// A field of the regtest history's payment `id`.
fn recorded(id: &str, key: &str) -> J {
    sample(REGTEST)
        .into_iter()
        .find(|row| row["id"] == id)
        .unwrap()[key]
        .clone()
}

/// Secrets a record carries, none of which may be stored: the preimages and
/// invoices of the three settled Lightning payments.
fn secrets() -> Vec<String> {
    [RECEIPT, SEND, OFFER]
        .iter()
        .flat_map(|id| [recorded(id, "ref"), recorded(id, "hash")])
        .map(|value| value.as_str().unwrap().to_owned())
        .collect()
}

/// The owner's Coinos user id, kept apart from the account id `aid`.
const OWNER: &str = "0wner-uid-5entinel";
/// An owner whose main account id is their user id, as Coinos stores it.
const MAIN: &str = "0e000000-0000-4000-8000-00000000beef";

pub(super) fn id(n: u32) -> String {
    format!("00000000-0000-4000-8000-{n:012}")
}

/// A record as the server stores it, with `extra` fields.
pub(super) fn record(n: u32, kind: &str, amount: i64, created: i64, extra: J) -> J {
    let mut row = json!({
        "id": id(n), "aid": AID, "uid": OWNER, "type": kind, "amount": amount,
        "confirmed": true, "created": created, "rate": 95000.5, "currency": "EUR",
    });
    for (key, value) in extra.as_object().unwrap() {
        row[key] = value.clone();
    }
    row
}

/// One record of every type and direction, newest first as Coinos lists
/// them, plus two unconfirmed ones.
pub(super) fn payments() -> Vec<J> {
    let t = |minutes: i64| 1_733_400_000_000 + minutes * 60_000;
    let mut rows = vec![
        // A Lightning receipt with a tip: credit() stores amount - tip.
        record(
            1,
            "lightning",
            2000,
            t(1),
            json!({"iid": id(91), "tip": 100,
            "hash": recorded(RECEIPT, "hash"), "payment_hash": RECEIPT_HASH, "ref": recorded(RECEIPT, "ref"),
            "memo": "{\"kind\":9734,\"pubkey\":\"zapper\"}", "path": "/pay", "items": [{"name": "coffee"}]}),
        ),
        // A Lightning payment, finalized: ref is the preimage, hash the invoice.
        record(
            2,
            "lightning",
            -1500,
            t(2),
            json!({"fee": 3, "ourfee": 2,
            "hash": recorded(SEND, "hash"), "ref": recorded(SEND, "ref"), "memo": "thanks"}),
        ),
        // An on-chain deposit: ref `…:txid:vout`, hash the address paid.
        record(
            3,
            "bitcoin",
            50_000,
            t(3),
            json!({"iid": id(93), "hash": ADDRESS,
            "ref": format!("{ADDRESS}:{TX_IN}:1")}),
        ),
        // An on-chain withdrawal: hash is the txid.
        record(
            4,
            "bitcoin",
            -30_000,
            t(4),
            json!({"fee": 500, "ourfee": 300, "hash": TX_OUT}),
        ),
        record(
            5,
            "liquid",
            10_000,
            t(5),
            json!({"hash": LIQUID_ADDRESS,
            "ref": format!("{LIQUID_IN}:0")}),
        ),
        record(
            6,
            "liquid",
            -5000,
            t(6),
            json!({"fee": 30, "ourfee": 0, "hash": LIQUID_OUT}),
        ),
        // Internal: ref is the other user's uid, `with` their profile.
        record(
            7,
            "internal",
            1000,
            t(7),
            json!({"tip": 50, "ref": COUNTERPARTY,
            "with": {"username": "alice", "pubkey": "npub-alice"}}),
        ),
        record(
            8,
            "internal",
            -700,
            t(8),
            json!({"tip": 70, "fee": 0, "ourfee": 0,
            "ref": COUNTERPARTY, "with": {"username": "alice"}}),
        ),
        record(
            9,
            "bolt12",
            3000,
            t(9),
            json!({"payment_hash": OFFER_HASH, "ref": recorded(OFFER, "ref"), "hash": recorded(OFFER, "hash")}),
        ),
        record(
            10,
            "ecash",
            -400,
            t(10),
            json!({"fee": 0, "ourfee": 4, "memo": "cashu-token-id"}),
        ),
        record(
            11,
            "fund",
            600,
            t(11),
            json!({"memo": "fund-id", "ref": COUNTERPARTY}),
        ),
        record(12, "reconcile", -10, t(12), json!({"tip": null})),
        // Not settled: a pending deposit and an in-flight payment.
        record(
            13,
            "bitcoin",
            20_000,
            t(13),
            json!({"confirmed": false, "hash": ADDRESS,
            "ref": format!("{TX_IN}:2")}),
        ),
        record(
            14,
            "lightning",
            -900,
            t(14),
            json!({"confirmed": false, "fee": 9, "ourfee": 0,
            "hash": PAID_INVOICE}),
        ),
    ];
    rows.reverse();
    rows
}

fn body(payments: &[J]) -> String {
    json!({"payments": payments, "count": payments.len(), "incoming": {}, "outgoing": {}})
        .to_string()
}

/// A fake answering `/payments` with `payments`, `/invoices` with none and
/// `/me` with `me`.
fn fake(payments: Vec<J>, me: u16) -> loopback::Fake {
    fake_with(payments, vec![], me)
}

/// [`fake`] answering `/invoices` with `invoices`.
pub(super) fn fake_with(payments: Vec<J>, invoices: Vec<J>, me: u16) -> loopback::Fake {
    serve("coinos", move |_, _, target| {
        match target.split('?').next().unwrap() {
            "/payments" => (200, body(&payments)),
            "/invoices" => (200, J::Array(invoices.clone()).to_string()),
            "/me" if me == 200 => (200, r#"{"id":"x","username":"me"}"#.into()),
            "/me" => (me, "Unauthorized".into()),
            _ => (404, "{}".into()),
        }
    })
}

pub(super) fn targets(fake: &loopback::Fake) -> Vec<String> {
    fake.seen
        .lock()
        .unwrap()
        .iter()
        .map(|r| r.target.clone())
        .collect()
}

/// Binds the book to `environment`, as the regtest invoices need.
pub(super) fn bind(conn: &Connection, environment: &str) {
    conn.execute("INSERT INTO book_network_bindings(profile_id,environment_id,environment,domains_json,acknowledgements_json,inventory_digest,created_at) VALUES('p','env',?,'[]','[]','','2025-01-01')", [environment]).unwrap();
}

/// A sync into a fresh regtest book.
fn sync_with(payments: Vec<J>) -> (loopback::Fake, loopback::Run) {
    let fake = fake(payments, 401);
    let run = loopback::run_prepared(
        &backend("coinos", &fake.url),
        "coinos",
        "",
        true,
        online(),
        &|conn| bind(conn, "regtest"),
    );
    (fake, run)
}

/// A stored cell as text (a `Text` or `Blob` cell's bytes, not their debug list).
pub(super) fn shown(cell: kassiber_store::rusqlite::types::ValueRef<'_>) -> String {
    use kassiber_store::rusqlite::types::ValueRef;
    match cell {
        ValueRef::Text(bytes) | ValueRef::Blob(bytes) => {
            String::from_utf8_lossy(bytes).into_owned()
        }
        ValueRef::Integer(n) => n.to_string(),
        ValueRef::Real(f) => f.to_string(),
        ValueRef::Null => String::new(),
    }
}

type Row = (String, String, String, i64, i64, String);
fn rows(conn: &Connection) -> Vec<Row> {
    let mut statement = conn
        .prepare("SELECT external_id, kind, direction, amount, fee, occurred_at FROM transactions ORDER BY occurred_at")
        .unwrap();
    statement
        .query_map([], |r| {
            Ok((
                r.get(0)?,
                r.get(1)?,
                r.get(2)?,
                r.get(3)?,
                r.get(4)?,
                r.get(5)?,
            ))
        })
        .unwrap()
        .collect::<Result<_, _>>()
        .unwrap()
}
fn raw_of(conn: &Connection, n: u32) -> J {
    let raw: String = conn
        .query_row(
            "SELECT raw_json FROM transactions WHERE external_id=?",
            [format!("coinos:{}", id(n))],
            |r| r.get(0),
        )
        .unwrap();
    serde_json::from_str(&raw).unwrap()
}

#[test]
fn coinos_reads_its_payments_and_maps_every_type() {
    let (fake, run) = sync_with(payments());
    let result = run.result.unwrap();
    assert_eq!(at(&result, "imported"), &Py::from(12), "{result:?}");
    assert_eq!(at(&result, "input_format"), &s("coinos_api"));
    assert_eq!(
        kassiber_pyjson::dumps(at(&result, "skipped"), &Default::default()).unwrap(),
        r#"{"unconfirmed_payments": 2}"#
    );
    // The read-only token cannot read a balance.
    assert_eq!(get(&result, "provider_balance"), None);
    // The payments, then the invoices, each carrying the token as a bearer
    // token.
    assert_eq!(targets(&fake), ["/payments", "/invoices"]);
    assert!(fake.seen.lock().unwrap().iter().all(|r| r.signed));
    let at = |minutes: i64| {
        let seconds = 1_733_400_000 + minutes * 60;
        utc_iso(seconds as f64).unwrap()
    };
    let row = |n: u32, kind: &str, amount_sat: i64, fee_sat: i64, minutes: i64| -> Row {
        let direction = if kind == "deposit" {
            "inbound"
        } else {
            "outbound"
        };
        (
            format!("coinos:{}", id(n)),
            kind.into(),
            direction.into(),
            amount_sat * 1000,
            fee_sat * 1000,
            at(minutes),
        )
    };
    assert_eq!(
        rows(&run.conn),
        vec![
            // A receipt is its amount plus the tip Coinos keeps apart.
            row(1, "deposit", 2100, 0, 1),
            // A payment's fee is the routing fee plus Coinos's own.
            row(2, "withdrawal", 1500, 5, 2),
            row(3, "deposit", 50_000, 0, 3),
            row(4, "withdrawal", 30_000, 800, 4),
            row(5, "deposit", 10_000, 0, 5),
            row(6, "withdrawal", 5000, 30, 6),
            row(7, "deposit", 1050, 0, 7),
            // An internal payment's tip leaves with its fees.
            row(8, "withdrawal", 700, 70, 8),
            row(9, "deposit", 3000, 0, 9),
            row(10, "withdrawal", 400, 4, 10),
            row(11, "deposit", 600, 0, 11),
            row(12, "withdrawal", 10, 0, 12),
        ]
    );
    // Rails: on chain carries its txid, everything else its rail marker.
    let rail = |n| raw_of(&run.conn, n)["normalized_network"].clone();
    for (n, expected) in [
        (1, json!("lightning")),
        (2, json!("lightning")),
        (3, J::Null),
        (4, J::Null),
        (5, json!("liquid")),
        (6, json!("liquid")),
        (7, json!("internal")),
        (8, json!("internal")),
        (9, json!("lightning")),
        (10, json!("ecash")),
        (11, json!("internal")),
        (12, json!("internal")),
    ] {
        assert_eq!(rail(n), expected, "payment {n}");
    }
    let deposit = raw_of(&run.conn, 3);
    assert_eq!(deposit["txid"], json!(TX_IN));
    assert_eq!(deposit["vout"], json!(1));
    assert_eq!(deposit["_kassiber_address"], json!(ADDRESS));
    assert_eq!(raw_of(&run.conn, 4)["txid"], json!(TX_OUT));
    // A Liquid txid is never read as a Bitcoin transaction.
    let liquid = raw_of(&run.conn, 5);
    assert_eq!(liquid["liquid_txid"], json!(LIQUID_IN));
    assert_eq!(liquid["liquid_address"], json!(LIQUID_ADDRESS));
    assert_eq!(liquid.get("txid"), None);
    assert_eq!(raw_of(&run.conn, 6)["liquid_txid"], json!(LIQUID_OUT));
    assert_eq!(raw_of(&run.conn, 1)["payment_hash"], json!(RECEIPT_HASH));
    // Another account than the owner's main one keeps its id.
    assert_eq!(raw_of(&run.conn, 1)["aid"], json!(AID));
    assert_eq!(raw_of(&run.conn, 9)["payment_hash"], json!(OFFER_HASH));
    // No row is priced: Coinos's rate is a display rate.
    assert_eq!(
        count(
            &run.conn,
            "SELECT count(*) FROM transactions WHERE pricing_source_kind IS NOT NULL"
        ),
        0
    );
    // Every row is BTC.
    assert_eq!(
        count(
            &run.conn,
            "SELECT count(*) FROM transactions WHERE asset != 'BTC'"
        ),
        0
    );
}

/// raw_json is an allowlist: a preimage, an invoice, the counterparty, a
/// memo (a zap request names pubkeys), `with`, `path`, `items` and `uid`
/// never reach a stored row, in any column.
#[test]
fn coinos_never_stores_a_preimage_invoice_or_counterparty() {
    // The main account's id is the owner's user id (Coinos stores it so).
    let mut rows = payments();
    for row in &mut rows {
        row["uid"] = json!(MAIN);
        row["aid"] = json!(MAIN);
    }
    let (_, run) = sync_with(rows);
    run.result.unwrap();
    let mut statement = run.conn.prepare("SELECT * FROM transactions").unwrap();
    let width = statement.column_count();
    let stored: Vec<String> = statement
        .query_map([], |r| {
            Ok((0..width)
                .map(|i| shown(r.get_ref(i).unwrap()))
                .collect::<Vec<_>>()
                .join("|"))
        })
        .unwrap()
        .collect::<Result<_, _>>()
        .unwrap();
    assert_eq!(stored.len(), 12);
    let stored = stored.join("\n");
    // The dump holds the stored text: the kept txid and payment hash are in it.
    assert!(stored.contains(TX_OUT) && stored.contains(RECEIPT_HASH));
    for secret in secrets().iter().map(String::as_str).chain([
        PAID_INVOICE,
        COUNTERPARTY,
        "alice",
        "zapper",
        "thanks",
        "cashu-token-id",
        "fund-id",
        "coffee",
        "/pay",
        MAIN,
    ]) {
        assert!(!stored.contains(secret), "{secret} was stored");
    }
    for n in 1..=12 {
        let raw = raw_of(&run.conn, n);
        for key in ["ref", "hash", "with", "memo", "path", "items", "uid", "aid"] {
            assert_eq!(raw.get(key), None, "payment {n} kept {key}");
        }
    }
}

#[test]
fn a_second_sync_stores_nothing_twice_and_takes_newly_confirmed_payments() {
    let (_, first) = sync_with(payments());
    first.result.unwrap();
    // The pending deposit confirmed; the in-flight payment failed and
    // Coinos removed it.
    let mut later = payments();
    later.retain(|row| row["id"] != json!(id(14)));
    for row in &mut later {
        if row["id"] == json!(id(13)) {
            row["confirmed"] = json!(true);
        }
    }
    let fake = self::fake(later, 401);
    let again = loopback::sync(
        &first.conn,
        &backend("coinos", &fake.url),
        "coinos",
        "",
        true,
        online(),
    )
    .unwrap();
    assert_eq!(at(&again, "imported"), &Py::from(1), "{again:?}");
    assert_eq!(count(&first.conn, "SELECT count(*) FROM transactions"), 13);
}

/// The three parts of a current read-only token.
fn ro_parts() -> Vec<String> {
    loopback::jwt(r#"{"id":"u-ro"}"#)
        .split('.')
        .map(str::to_owned)
        .collect()
}

/// Anything but a current read-only token is refused before any request,
/// and the error quotes no part of it.

#[test]
fn spending_expired_and_malformed_tokens_make_no_request() {
    let fake = fake(payments(), 401);
    let cases = [
        // The main token: an id without `-ro`.
        (
            loopback::jwt(r#"{"id":"5f0c3a2e-8d1b-4c6e-9a7f-2b4d6e8f0a1c","iat":1}"#),
            "can spend",
        ),
        (loopback::jwt(r#"{"id":"u-ro","exp":1000}"#), "has expired"),
        (
            loopback::jwt(r#"{"id":"u-ro","exp":"never"}"#),
            "not a Coinos API token",
        ),
        (loopback::jwt(r#"{"uid":"u-ro"}"#), "not a Coinos API token"),
        (loopback::jwt(r#"["u-ro"]"#), "not a Coinos API token"),
        (
            "synthetic-coinos-token".to_owned(),
            "not a Coinos API token",
        ),
        ("a.b".to_owned(), "not a Coinos API token"),
        ("a.!!.c".to_owned(), "not a Coinos API token"),
        // A read-only payload with a header or signature that is no JWT's.
        (
            format!("bm90anNvbg.{}.{}", ro_parts()[1], ro_parts()[2]),
            "not a Coinos API token",
        ),
        (
            format!("{}.{}.a!b", ro_parts()[0], ro_parts()[1]),
            "not a Coinos API token",
        ),
        (
            format!("{}.", loopback::coinos_token()),
            "not a Coinos API token",
        ),
    ];
    for (token, said) in cases {
        let mut stored = backend("coinos", &fake.url);
        stored["token"] = json!(token);
        let run = run(&stored, "coinos", "", true, online());
        let error = run.result.unwrap_err();
        assert_eq!(error.code, "auth_error", "{token}");
        assert!(error.message.contains(said), "{token}: {}", error.message);
        assert!(error.hint.as_deref().unwrap().contains("read-only token"));
        let shown = kassiber_pyjson::dumps(&error.envelope(None), &Default::default()).unwrap();
        assert!(!shown.contains(&token), "{shown}");
        assert_eq!(count(&run.conn, "SELECT count(*) FROM transactions"), 0);
    }
    // A token whose expiry is still ahead is read.
    let mut stored = backend("coinos", &fake.url);
    stored["token"] = json!(loopback::jwt(r#"{"id":"u-ro","exp":99999999999}"#));
    let error = run(&stored, "coinos", "", true, online())
        .result
        .unwrap_err();
    assert_eq!(error.code, "auth_error");
    assert!(error.message.contains("HTTP 401"), "{}", error.message);
    assert_eq!(targets(&fake), ["/payments"]);
}

#[test]
fn coinos_reads_need_consent_and_an_open_gate() {
    let fake = fake(payments(), 401);
    let refused = run(&backend("coinos", &fake.url), "coinos", "", false, online());
    assert_eq!(refused.result.unwrap_err().code, "interaction_required");
    let offline = Arc::new(AtomicBool::new(true));
    let blocked = run(&backend("coinos", &fake.url), "coinos", "", true, offline);
    assert_eq!(blocked.result.unwrap_err().code, "network_egress_disabled");
    assert!(fake.seen.lock().unwrap().is_empty());
    assert_eq!(count(&blocked.conn, "SELECT count(*) FROM transactions"), 0);
}

/// A refusal echoing the token shows it withheld; a page echoing it
/// imports nothing.
#[test]
fn an_echoed_token_never_leaves_and_stores_nothing() {
    let token = loopback::coinos_token();
    let echo = token.clone();
    let refused = serve("coinos", move |_, _, _| (401, format!("bad token {echo}")));
    let error = run(
        &backend("coinos", &refused.url),
        "coinos",
        "",
        true,
        online(),
    )
    .result
    .unwrap_err();
    assert_eq!(error.code, "auth_error");
    let shown = kassiber_pyjson::dumps(&error.envelope(None), &Default::default()).unwrap();
    assert!(!shown.contains(&token), "{shown}");
    let mut rows = payments();
    rows[0]["memo"] = json!(format!("Bearer {token}"));
    let (_, run) = sync_with(rows);
    let error = run.result.unwrap_err();
    assert_eq!(error.code, "credential_echo", "{}", error.message);
    let shown = kassiber_pyjson::dumps(&error.envelope(None), &Default::default()).unwrap();
    assert!(!shown.contains(&token), "{shown}");
    assert_eq!(count(&run.conn, "SELECT count(*) FROM transactions"), 0);
}

/// A payment Kassiber cannot book exactly refuses the whole sync, naming it.
#[test]
fn unknown_types_and_inexact_amounts_refuse_the_sync() {
    let with = |n: u32, key: &str, value: J| {
        let mut rows = payments();
        for row in &mut rows {
            if row["id"] == json!(id(n)) {
                row[key] = value.clone();
            }
        }
        rows
    };
    let cases = [
        (
            with(2, "type", json!("onchainx")),
            "(type 'onchainx') is a payment type Kassiber does not map",
        ),
        // An unconfirmed row's type is read too.
        (
            with(14, "type", json!("swap")),
            "(type 'swap') is a payment type Kassiber does not map",
        ),
        (with(2, "type", json!(loopback::KEY)), "(type 'unknown')"),
        (with(2, "amount", json!(-1500.5)), "is not whole sats"),
        (with(2, "amount", json!("-1500")), "is not whole sats"),
        (with(2, "fee", json!(0.3)), "is not whole sats"),
        (with(2, "ourfee", json!(-1)), "a negative fee or tip"),
        (with(1, "fee", json!(1)), "a fee on a receipt"),
        (with(2, "amount", json!(0)), "an amount of zero"),
        // A tip on a negative non-internal row: an old send or unclamped receipt.
        (with(2, "tip", json!(10)), "whose direction is unknown"),
        (with(2, "confirmed", J::Null), "no confirmed flag"),
        (with(2, "created", J::Null), "no creation time"),
        (with(4, "hash", json!("not-a-txid")), "no transaction id"),
        (with(3, "ref", json!("abc:1")), "no transaction id"),
        (with(3, "ref", json!(TX_IN)), "no transaction id"),
        (
            with(5, "ref", json!(format!("{LIQUID_IN}:x"))),
            "no transaction id",
        ),
    ];
    for (rows, said) in cases {
        let (_, run) = sync_with(rows);
        let error = run.result.unwrap_err();
        assert_eq!(error.code, "validation", "{said}: {}", error.message);
        assert!(
            error
                .message
                .starts_with("Coinos transaction '00000000-0000-4000-8000-"),
            "{}",
            error.message
        );
        assert!(error.message.contains(said), "{said}: {}", error.message);
        assert_eq!(count(&run.conn, "SELECT count(*) FROM transactions"), 0);
    }
    // A record listed twice, or a count that disagrees, is a broken answer.
    let mut twice = payments();
    twice.push(twice[0].clone());
    let (_, doubled) = sync_with(twice);
    assert_eq!(doubled.result.unwrap_err().code, "protocol_error");
    let fake = serve("coinos", |_, _, _| {
        (200, json!({"payments": [], "count": 3}).to_string())
    });
    let error = run(&backend("coinos", &fake.url), "coinos", "", true, online())
        .result
        .unwrap_err();
    assert_eq!(error.code, "protocol_error");
}

#[test]
fn base64url_reads_only_the_url_alphabet_without_leftover_bits() {
    use super::super::coinos::read_only_token as check;
    assert!(check(&loopback::coinos_token(), 0).is_ok());
    // Standard base64's `+` and `/` are not base64url.
    let payload = kassiber_chain::encode_base64(br#"{"id":"u-ro","n":">>>???"}"#);
    assert!(payload.contains('+') || payload.contains('/'), "{payload}");
    assert!(check(&format!("e30.{}.c2ln", payload.trim_end_matches('=')), 0).is_err());
    // A last character with bits set beyond the data is refused.
    let ok = loopback::jwt(r#"{"id":"u-ro"}"#);
    let payload = ok.split('.').nth(1).unwrap().to_owned();
    let mut bent = payload.clone();
    let last = bent.pop().unwrap();
    bent.push(if last == 'Q' { 'R' } else { 'B' });
    assert!(check(&ok.replace(&payload, &bent), 0).is_err());
}

/// `GET /payments` with the read-only token on the regtest stack (official
/// coinos-server d1db874a, 2026-12-05; docs/exchanges/samples/coinos): one
/// account's whole history, every type but ecash and funds.
pub(super) const REGTEST: &str =
    include_str!("../../../../../../docs/exchanges/samples/coinos/payments.json");
/// The same account while a Lightning payment was still in flight.
const REGTEST_IN_FLIGHT: &str =
    include_str!("../../../../../../docs/exchanges/samples/coinos/payments-inflight.json");

pub(super) fn sample(text: &str) -> Vec<J> {
    serde_json::from_str::<J>(text).unwrap()["payments"]
        .as_array()
        .unwrap()
        .clone()
}

/// Every recorded payment imports, and the book's BTC balance is the
/// account's: 1,543,299 sats, the balance `/me` showed after the scenarios.
#[test]
fn the_regtest_history_imports_to_the_accounts_balance() {
    let recorded = sample(REGTEST);
    let (_, run) = sync_with(recorded.clone());
    let result = run.result.unwrap();
    assert_eq!(at(&result, "imported"), &Py::from(17), "{result:?}");
    assert_eq!(
        kassiber_pyjson::dumps(at(&result, "skipped"), &Default::default()).unwrap(),
        r#"{"unconfirmed_payments": 0}"#
    );
    let balance = count(
        &run.conn,
        "SELECT SUM(CASE WHEN direction='inbound' THEN amount ELSE -amount-fee END) FROM transactions",
    );
    assert_eq!(balance, 1_543_299_000);
    // The routed Lightning payment: 3 sat routing fee, 128 sat Coinos fee.
    let routed = rows(&run.conn)
        .into_iter()
        .find(|row| row.0 == "coinos:39ce3ecf-999e-427a-8780-5b8724ee773d")
        .unwrap();
    assert_eq!((routed.3, routed.4), (200_000_000, 131_000));
    // Bob's internal payment with his 3,000 sat tip.
    let tipped: i64 = count(
        &run.conn,
        "SELECT amount FROM transactions WHERE external_id='coinos:9cdedefc-5599-4043-807a-cc7430d8d553'",
    );
    assert_eq!(tipped, 33_000_000);
    // The on-chain send names its txid; the Liquid send its Liquid txid.
    let raw = |id: &str| -> J {
        let text: String = run
            .conn
            .query_row(
                "SELECT raw_json FROM transactions WHERE external_id=?",
                [format!("coinos:{id}")],
                |r| r.get(0),
            )
            .unwrap();
        serde_json::from_str(&text).unwrap()
    };
    assert_eq!(
        raw("9695b602-e71b-461f-8f62-3144642e0dac")["txid"],
        json!("4ebf1cfe04873ee1417e9ee2dd2a5304f3a2e7280069563f39edfac250dacf4b")
    );
    let deposit = raw("be2deaba-ff0b-4f7f-ba27-50c1f4aa6a5c");
    assert_eq!(
        deposit["txid"],
        json!("defb8d626c84c457a86df12fa2622e84f249e56375f7d9dacb4bdda59486970e")
    );
    assert_eq!(deposit["vout"], json!(0));
    assert_eq!(
        deposit["_kassiber_address"],
        json!("bcrt1qe2ykhr83djn673q4jqt78lqpvcs4y7jr3cea54")
    );
    let liquid = raw("d8ea3b7b-e808-47fe-b822-553ddaea546b");
    assert_eq!(
        liquid["liquid_txid"],
        json!("cb64d8faea39f360e47a66c67bd683350287cdadc151748f0cf13bd9b624751c")
    );
    assert_eq!(liquid["normalized_network"], json!("liquid"));
    assert_eq!(liquid.get("txid"), None);
    // Every settled Lightning and BOLT12 payment names its hash (a send's
    // from its bolt11, matching its preimage); an internal payment never
    // does, although Coinos minted a bolt11 for it.
    let hashed: std::collections::BTreeMap<String, Option<String>> = hashes(&run.conn)
        .into_iter()
        .map(|(id, hash, _)| (id, hash))
        .collect();
    for record in &recorded {
        let id = format!("coinos:{}", record["id"].as_str().unwrap());
        let expected = match record["type"].as_str().unwrap() {
            "lightning" | "bolt12" => Some(record["payment_hash"].as_str().map_or_else(
                || {
                    [
                        (SEND, SEND_HASH),
                        (
                            "3fbb399f-a494-4e93-bf0a-c3f0cbffe416",
                            "48adcd6ccfce3136388950977850cc035273f5aa581abe2e42a9cb496650a039",
                        ),
                    ]
                    .iter()
                    .find(|(send, _)| id.ends_with(send))
                    .unwrap()
                    .1
                    .to_owned()
                },
                str::to_owned,
            )),
            _ => None,
        };
        assert_eq!(hashed[&id], expected, "{id}");
    }
    assert_eq!(
        raw("46be916b-0f76-4d15-91cf-dcac636c1dc8")["liquid_address"],
        json!("ert1qja7sgyyaek8c6pg4v5eaxvaexv6mv2pkpq0wdt")
    );
    // Nothing of a record's secrets or counterparties is stored: no
    // preimage or counterparty (`ref`), no invoice (`hash` of a Lightning,
    // BOLT12 or internal row), no raw transaction (`hex`), memo or profile.
    let mut statement = run.conn.prepare("SELECT * FROM transactions").unwrap();
    let width = statement.column_count();
    let stored: String = statement
        .query_map([], |r| {
            Ok((0..width)
                .map(|i| shown(r.get_ref(i).unwrap()))
                .collect::<Vec<_>>()
                .join("|"))
        })
        .unwrap()
        .collect::<Result<Vec<String>, _>>()
        .unwrap()
        .join("\n");
    // The dump holds the stored text: a kept txid is in it. The owner's user
    // id, which is also the main account's `aid` on every send, is not.
    assert!(stored.contains("4ebf1cfe04873ee1417e9ee2dd2a5304f3a2e7280069563f39edfac250dacf4b"));
    assert!(!stored.contains("a4c858da-0535-4381-ba2d-91301c4fde24"));
    let evidence: String = run
        .conn
        .prepare("SELECT raw_json FROM transactions")
        .unwrap()
        .query_map([], |r| r.get::<_, String>(0))
        .unwrap()
        .collect::<Result<Vec<_>, _>>()
        .unwrap()
        .join("\n");
    let mut dropped = 0;
    for record in &recorded {
        let kind = record["type"].as_str().unwrap();
        let mut secrets: Vec<String> = vec![];
        if let Some(reference) = record["ref"].as_str() {
            secrets.push(reference.to_owned());
        }
        if matches!(kind, "lightning" | "bolt12" | "internal") {
            secrets.push(record["hash"].as_str().unwrap().to_owned());
        }
        if let Some(value) = record["hex"].as_str() {
            secrets.push(value.to_owned());
        }
        // A memo may read like Kassiber's own description ("on-chain
        // deposit"), so it is looked for in the evidence only.
        if let Some(memo) = record["memo"].as_str() {
            assert!(!evidence.contains(memo), "{} stored {memo}", record["id"]);
            dropped += 1;
        }
        if let Some(with) = record["with"].as_object() {
            secrets.extend(
                with.values()
                    .filter_map(J::as_str)
                    .filter(|v| v.len() > 3)
                    .map(str::to_owned),
            );
        }
        for secret in secrets {
            assert!(
                !stored.contains(&secret),
                "{} stored {secret}",
                record["id"]
            );
            dropped += 1;
        }
    }
    assert!(dropped > 40, "{dropped}");
}

/// A Lightning payment in flight is left out and counted; once Coinos
/// reverses it, it leaves no trace, and nothing was stored for it.
#[test]
fn the_regtest_in_flight_payment_is_left_out() {
    let (_, run) = sync_with(sample(REGTEST_IN_FLIGHT));
    let result = run.result.unwrap();
    assert_eq!(at(&result, "imported"), &Py::from(10), "{result:?}");
    assert_eq!(
        kassiber_pyjson::dumps(at(&result, "skipped"), &Default::default()).unwrap(),
        r#"{"unconfirmed_payments": 1}"#
    );
    assert_eq!(
        count(&run.conn, "SELECT count(*) FROM transactions WHERE external_id='coinos:b11bb381-2783-444b-968e-75a541dd6820'"),
        0
    );
}

/// Each row's typed `payment_hash` and `payment_hash_source`, by payment.
fn hashes(conn: &Connection) -> Vec<(String, Option<String>, Option<String>)> {
    let mut statement = conn
        .prepare("SELECT external_id, payment_hash, payment_hash_source FROM transactions ORDER BY occurred_at")
        .unwrap();
    statement
        .query_map([], |r| Ok((r.get(0)?, r.get(1)?, r.get(2)?)))
        .unwrap()
        .collect::<Result<_, _>>()
        .unwrap()
}

/// A Lightning receipt keeps its stated payment hash, a Lightning send the
/// one its bolt11 names, a BOLT12 receipt its own: each in the typed column
/// with Strike's `importer` source, so custody links it to the other
/// side's Lightning row. No other row has one.
#[test]
fn lightning_payments_store_their_payment_hash() {
    let (_, run) = sync_with(payments());
    run.result.unwrap();
    let hashed: Vec<_> = hashes(&run.conn)
        .into_iter()
        .filter(|row| row.1.is_some())
        .collect();
    let row = |n: u32, hash: &str| {
        (
            format!("coinos:{}", id(n)),
            Some(hash.to_owned()),
            Some("importer".to_owned()),
        )
    };
    assert_eq!(
        hashed,
        vec![row(1, RECEIPT_HASH), row(2, SEND_HASH), row(9, OFFER_HASH)]
    );
}

/// Coinos books a BOLT12 send as `lightning` with the BOLT12 invoice in
/// `hash`, and a keysend with its 64-hex label there: Kassiber decodes
/// neither, so the hash is the one the preimage proves, with no invoice
/// network to check (also in a mainnet book). Without a preimage there is
/// no hash, also when the record states one.
#[test]
fn bolt12_and_keysend_sends_take_the_hash_their_preimage_proves() {
    let send = |n: u32, hash: J, preimage: J| {
        record(
            n,
            "lightning",
            -1000,
            1_733_400_000_000 + i64::from(n) * 60_000,
            json!({"fee": 0, "ourfee": 1, "hash": hash, "ref": preimage}),
        )
    };
    let mut stated = send(4, json!(TX_OUT), J::Null);
    stated["payment_hash"] = json!(SEND_HASH);
    let rows = vec![
        stated,
        send(3, recorded(OFFER, "hash"), J::Null),
        send(2, json!(TX_IN), recorded(SEND, "ref")),
        send(1, recorded(OFFER, "hash"), recorded(OFFER, "ref")),
    ];
    let fake = fake(rows, 401);
    let run = run(&backend("coinos", &fake.url), "coinos", "", true, online());
    run.result.unwrap();
    let paid = |n: u32, hash: Option<&str>| {
        (
            format!("coinos:{}", id(n)),
            hash.map(str::to_owned),
            hash.map(|_| "importer".to_owned()),
        )
    };
    assert_eq!(
        hashes(&run.conn),
        vec![
            paid(1, Some(OFFER_HASH)),
            paid(2, Some(SEND_HASH)),
            paid(3, None),
            paid(4, None)
        ]
    );
}

/// A bolt11 Kassiber cannot read, hashes that disagree, or an invoice of
/// another network than the book's refuse the whole sync, naming the
/// payment; nothing is stored.
#[test]
fn unreadable_or_contradicting_lightning_payments_refuse_the_sync() {
    let with = |n: u32, key: &str, value: J| {
        let mut rows = payments();
        for row in &mut rows {
            if row["id"] == json!(id(n)) {
                row[key] = value.clone();
            }
        }
        rows
    };
    let cases = [
        (
            with(2, "hash", json!("lnbcrt15u1pnnotaninvoice")),
            "a Lightning invoice Kassiber cannot read",
        ),
        (
            with(2, "ref", recorded(RECEIPT, "ref")),
            "a payment hash its invoice or preimage does not name",
        ),
        (
            with(1, "payment_hash", json!(SEND_HASH)),
            "a payment hash its invoice or preimage does not name",
        ),
        (
            with(1, "payment_hash", json!("f694")),
            "a payment hash that is not 64 hex digits",
        ),
        (
            with(2, "ref", json!("not-a-preimage")),
            "a preimage that is not 64 hex digits",
        ),
    ];
    for (rows, said) in cases {
        let (_, run) = sync_with(rows);
        let error = run.result.unwrap_err();
        assert_eq!(error.code, "validation", "{said}: {}", error.message);
        assert!(
            error
                .message
                .starts_with("Coinos transaction '00000000-0000-4000-8000-"),
            "{}",
            error.message
        );
        assert!(error.message.contains(said), "{said}: {}", error.message);
        assert_eq!(count(&run.conn, "SELECT count(*) FROM transactions"), 0);
    }
    // The regtest invoices in a mainnet book, and in a testnet book.
    for environment in [None, Some("test")] {
        let fake = fake(payments(), 401);
        let run = loopback::run_prepared(
            &backend("coinos", &fake.url),
            "coinos",
            "",
            true,
            online(),
            &|conn| {
                if let Some(environment) = environment {
                    bind(conn, environment);
                }
            },
        );
        let error = run.result.unwrap_err();
        let book = environment.unwrap_or("main");
        assert_eq!(error.code, "book_network_mismatch");
        assert_eq!(
            error.message,
            format!(
                "Coinos payment 'coinos:{}' pays a regtest Lightning invoice, but the book is {book}",
                id(1)
            )
        );
        assert_eq!(count(&run.conn, "SELECT count(*) FROM transactions"), 0);
    }
}

/// Rows an earlier build stored without a payment hash take it on the next
/// sync.
#[test]
fn a_sync_fills_the_payment_hash_an_earlier_build_left_out() {
    let (fake, first) = sync_with(payments());
    first.result.unwrap();
    first
        .conn
        .execute(
            "UPDATE transactions SET payment_hash = NULL, payment_hash_source = NULL, raw_json = json_remove(raw_json, '$._kassiber_payment_hash_by')",
            [],
        )
        .unwrap();
    loopback::sync(
        &first.conn,
        &backend("coinos", &fake.url),
        "coinos",
        "",
        true,
        online(),
    )
    .unwrap();
    assert_eq!(
        count(
            &first.conn,
            "SELECT count(*) FROM transactions WHERE payment_hash_source = 'importer'"
        ),
        3
    );
    // The sync's mark comes with the hash it fills.
    assert_eq!(
        count(
            &first.conn,
            "SELECT count(*) FROM transactions WHERE json_extract(raw_json, '$._kassiber_payment_hash_by') = 'coinos_api' AND payment_hash IS NOT NULL"
        ),
        3
    );
}

/// No file imports into a `coinos` wallet: only the sync writes it, so a
/// Phoenix export cannot fill an `importer` hash onto a hashless sync row
/// (an internal payment), and a generic file cannot add rows beside the
/// sync's. Nothing changes.
#[test]
fn no_file_imports_into_a_coinos_wallet() {
    let (_, run) = sync_with(payments());
    run.result.unwrap();
    let before = hashes(&run.conn);
    let internal = format!("coinos:{}", id(7));
    let phoenix = format!(
        "date,id,type,amount_msat,mining_fee_sat,service_fee_msat,payment_hash\n2024-12-05T12:07:00Z,{internal},lightning_received,1050000,0,0,{SEND_HASH}\n"
    );
    let generic = format!(
        "id,occurred_at,direction,asset,amount,fee,kind\r\n{internal},2024-12-05T12:07:00Z,inbound,BTC,0.0000105,0,deposit\r\n"
    );
    for (content, format) in [
        (phoenix.as_str(), crate::file_import::Format::Phoenix),
        (generic.as_str(), crate::file_import::Format::Csv),
    ] {
        let error =
            crate::file_import::tests::import_with(&run.conn, content, format, "Coinos", None)
                .unwrap_err();
        assert_eq!(error.code, "wallet_kind_mismatch", "{}", error.message);
        assert!(
            error.message.contains("only its API sync writes"),
            "{}",
            error.message
        );
    }
    assert_eq!(hashes(&run.conn), before);
}

/// The sync marks each row whose payment hash it wrote with its own reserved
/// key, which custody's loader reads as the hash's provenance; a row without
/// a hash has none. A file that brings the key along is stripped of it.
#[test]
fn the_sync_marks_the_hashes_it_wrote_and_no_file_can() {
    let (_, run) = sync_with(payments());
    run.result.unwrap();
    for n in 1..=12 {
        let marked = raw_of(&run.conn, n)
            .get("_kassiber_payment_hash_by")
            .cloned();
        let expected = [1, 2, 9].contains(&n).then(|| json!("coinos_api"));
        assert_eq!(marked, expected, "payment {n}");
    }
    let forged = "id,occurred_at,direction,asset,amount,fee,kind,payment_hash,payment_hash_source,raw_json\r\nforged,2024-12-05T12:00:00Z,inbound,BTC,0.0001,0,deposit,5555555555555555555555555555555555555555555555555555555555555555,importer,\"{\"\"_kassiber_payment_hash_by\"\": \"\"coinos_api\"\", \"\"type\"\": \"\"lightning\"\"}\"\r\n";
    crate::file_import::tests::import_with(
        &run.conn,
        forged,
        crate::file_import::Format::Csv,
        "Source",
        None,
    )
    .unwrap();
    let raw: String = run
        .conn
        .query_row(
            "SELECT raw_json FROM transactions WHERE external_id='forged'",
            [],
            |r| r.get(0),
        )
        .unwrap();
    let raw: J = serde_json::from_str(&raw).unwrap();
    assert_eq!(raw["type"], json!("lightning"));
    assert_eq!(raw.get("_kassiber_payment_hash_by"), None, "{raw}");
}

/// The wallet a sync creates takes the book's chain and network, as a new
/// Phoenix wallet does; a wallet an earlier build created with its backend
/// alone takes them on the next sync, and a stored value is never
/// overwritten, and an unreadable one is refused. A book without a network
/// binding adds nothing.
#[test]
fn the_coinos_wallet_takes_the_books_network() {
    let config = |conn: &Connection| -> J {
        let text: String = conn
            .query_row(
                "SELECT config_json FROM wallets WHERE label='Coinos'",
                [],
                |r| r.get(0),
            )
            .unwrap();
        serde_json::from_str(&text).unwrap()
    };
    let (server, synced) = sync_with(payments());
    synced.result.unwrap();
    let created = config(&synced.conn);
    assert_eq!(
        (&created["chain"], &created["network"]),
        (&json!("bitcoin"), &json!("regtest"))
    );
    // An earlier build's wallet: the backend alone, then the chain alone.
    for stored in [
        json!({"backend": created["backend"]}),
        json!({"backend": created["backend"], "chain": "bitcoin", "note": "kept"}),
    ] {
        synced
            .conn
            .execute(
                "UPDATE wallets SET config_json=? WHERE label='Coinos'",
                [stored.to_string()],
            )
            .unwrap();
        loopback::sync(
            &synced.conn,
            &backend("coinos", &server.url),
            "coinos",
            "",
            true,
            online(),
        )
        .unwrap();
        let filled = config(&synced.conn);
        assert_eq!(
            (&filled["chain"], &filled["network"]),
            (&json!("bitcoin"), &json!("regtest")),
            "{stored}"
        );
        assert_eq!(
            filled["note"],
            stored.get("note").cloned().unwrap_or(J::Null)
        );
    }
    // An unreadable configuration refuses the sync and is kept as stored.
    for stored in ["not json", "[1]"] {
        synced
            .conn
            .execute(
                "UPDATE wallets SET config_json=? WHERE label='Coinos'",
                [stored],
            )
            .unwrap();
        loopback::sync(
            &synced.conn,
            &backend("coinos", &server.url),
            "coinos",
            "",
            true,
            online(),
        )
        .unwrap_err();
        let kept: String = synced
            .conn
            .query_row(
                "SELECT config_json FROM wallets WHERE label='Coinos'",
                [],
                |r| r.get(0),
            )
            .unwrap();
        assert_eq!(kept, stored);
    }
    let unbound = {
        let server = fake(
            sample(REGTEST_IN_FLIGHT)
                .into_iter()
                .filter(|row| row["type"] != "lightning")
                .collect(),
            401,
        );
        run(
            &backend("coinos", &server.url),
            "coinos",
            "",
            true,
            online(),
        )
    };
    unbound.result.unwrap();
    let plain = config(&unbound.conn);
    assert_eq!(
        (plain.get("chain"), plain.get("network")),
        (None, None),
        "{plain}"
    );
}
