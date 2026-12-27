//! coinos v3's history export (`coinosv3_csv`): the file the self-custodial
//! coinos v3 app writes under Settings → Wallet as
//! `coinos-history-YYYY-MM-DD.csv` for both of its balances.
//!
//! Pinned to the v3 source at git.coinos.io (8249966, 2026-12-03):
//! `src/app.js` `historyCsv` writes the header and the Savings rows (one per
//! on-chain transaction of the BIP84 wallet); `src/features/ark.js`
//! `arkCsvRow` writes the Spending (Ark) rows. The gifts feature writes none.
//!
//! Savings rows are never booked: the Savings zpub belongs in a descriptor
//! wallet, which observes the same transactions. Only completed Spending
//! rows book, as plain movements; a coin the Ark server reports spent with no
//! movement explaining it (`spent-elsewhere`) is held for review, and so is
//! a newer export's Lightning receipt that may tell an earlier export's Ark
//! receive again (`possible-duplicate`). The `Invoice` column (a full BOLT11)
//! and the fiat column are dropped; a Lightning row keeps only the payment
//! hash, and an invoice or address of another network refuses the file.
use super::*;
use kassiber_custody::evidence::COINOSV3_IMPORT_MARK;

pub(in crate::file_import) const CSV_LAYOUTS: crate::file_import::signatures::Layouts = &[&[
    "date (utc)",
    "rail",
    "amount (sats)",
    "transaction / payment hash",
]];

/// The row field carrying what the import needs beyond the normalized
/// record. It never reaches the stored `raw_json`.
pub(super) const MARK: &str = "_coinosv3";
/// Hold reason of a `spent-elsewhere` row (stored excluded, tagged).
pub(super) const SPENT_ELSEWHERE: &str = "spent_elsewhere";
/// Hold reason of an `ln-receive` that may be a stored Ark receive told
/// again (stored excluded, tagged).
pub(super) const POSSIBLE_DUPLICATE: &str = "possible_duplicate";

const LABEL: &str = "coinos v3";
const HEADER: [&str; 13] = [
    "Date (UTC)",
    "Account",
    "Type",
    "Rail",
    "Amount (sats)",
    "Fee (sats)",
    "Net (sats)",
    "",
    "Status",
    "Transaction / payment hash",
    "To",
    "Invoice",
    "Note",
];

/// `t('savingLabel')` and `t('spendingLabel')` in every language the app
/// ships: English in `src/i18n.js`, the others in `src/locales/<code>.json`.
/// `id`, `mr`, `sw`, `ta`, `te`, `ur` and `vi` have no own label and fall
/// back to English.
const SAVINGS: [&str; 14] = [
    "Savings",
    "节余",
    "बचत",
    "Ahorros",
    "Économies",
    "الوفورات",
    "সংরক্ষণ করা হচ্ছে",
    "Poupança",
    "Экономия",
    "Einsparungen",
    "Risparmi",
    "節約",
    "Tasarruf Tasarrufları",
    "제품정보",
];
const SPENDING: [&str; 14] = [
    "Spending",
    "开支",
    "खर्च करना",
    "Gasto",
    "Dépenses",
    "الإنفاق",
    "খরচ করা হচ্ছে",
    "Gastar",
    "расходы",
    "Ausgaben",
    "Spesa",
    "ログイン",
    "Yapmak",
    "관련 상품",
];

/// What a Spending row's `Transaction / payment hash` names.
#[derive(Clone, Copy, PartialEq)]
enum Ref {
    /// The on-chain transaction (board funding, offboard, exit claim).
    Txid,
    /// The Ark round's transaction a renewal joined: no wallet observes it.
    /// One round can hold several paid renewals (one per coin, each its own
    /// row), so it identifies a row only with its date and fee.
    Round,
    /// A VTXO (`<txid>:<vout>`); a receive delivered as several coins names
    /// none.
    Vtxo { optional: bool },
    /// A Lightning payment hash, or none (then the invoice may name it).
    Lightning,
}

/// One Spending type: direction, Kassiber kind, the rails it rides, and
/// what its reference names. The one place a new type is mapped.
fn spending(kind: &str) -> Option<(bool, &'static str, &'static [&'static str], Ref)> {
    const ARK: &[&str] = &["ark"];
    Some(match kind {
        "receive" => (
            true,
            "receive",
            &["ark", "lightning"],
            Ref::Vtxo { optional: true },
        ),
        "ln-receive" => (true, "receive", &["lightning"], Ref::Lightning),
        "board" => (true, "deposit", &["onchain"], Ref::Txid),
        "send" => (false, "send", ARK, Ref::Vtxo { optional: false }),
        "ln-send" => (false, "send", &["lightning"], Ref::Lightning),
        "offboard" | "exit" => (false, "withdrawal", &["onchain"], Ref::Txid),
        "refresh" => (false, "fee", ARK, Ref::Round),
        "spent-elsewhere" => (false, "send", ARK, Ref::Vtxo { optional: false }),
        _ => return None,
    })
}

/// Rows an import counts but does not book, by reason.
#[derive(Debug, Default)]
pub(crate) struct Skipped {
    pub savings: i64,
    pub pending: i64,
    pub free_renewal: i64,
    pub duplicate: i64,
}

impl Skipped {
    pub(crate) fn total(&self) -> i64 {
        self.savings + self.pending + self.free_renewal + self.duplicate
    }
    pub(crate) fn envelope(&self) -> Py {
        dict(
            [
                ("savings", self.savings),
                ("pending", self.pending),
                ("free_renewal", self.free_renewal),
                ("duplicate", self.duplicate),
            ]
            .into_iter()
            .filter(|(_, n)| *n > 0)
            .map(|(k, n)| (k, Py::from(n))),
        )
    }
    /// The step after an import that left Savings rows out.
    pub(crate) fn next_step(&self) -> Option<String> {
        (self.savings > 0).then(|| format!(
            "Left {} Savings row(s) out: Savings is an on-chain wallet. In the coinos v3 app open Savings → Show public key, and add that zpub as a descriptor wallet (`kassiber wallets create --kind descriptor --descriptor 'wpkh(<zpub>/0/*)' --change-descriptor 'wpkh(<zpub>/1/*)'`, or paste it in the desktop's Add connection) so Kassiber observes those transactions itself; its boards, offboards and exits then meet this wallet's rows by txid.",
            self.savings
        ))
    }
}

fn refuse(row: usize, message: String) -> AppError {
    AppError::new("validation", format!("{LABEL} CSV row {row}: {message}"))
        .with_hint("Kassiber reads the export exactly as the coinos v3 app writes it (Settings → Wallet → export history) and refuses rows it cannot read without guessing. Export the history again and import the unedited file.")
}

/// The header the app writes; the fiat column names the chosen currency.
fn check_header(text: &str) -> Result<(), AppError> {
    let line = text.split(['\r', '\n']).next().unwrap_or_default();
    let line = line.strip_prefix('\u{feff}').unwrap_or(line);
    let cells: Vec<&str> = line.split(',').collect();
    let fiat = |cell: &str| {
        cell.strip_prefix("Net (")
            .and_then(|rest| rest.strip_suffix(" at the time)"))
            .is_some_and(|code| !code.is_empty() && code.chars().all(|c| c.is_ascii_alphanumeric()))
    };
    let matches = cells.len() == HEADER.len()
        && cells.iter().zip(HEADER).all(|(cell, expected)| {
            if expected.is_empty() {
                fiat(cell)
            } else {
                *cell == expected
            }
        });
    if matches {
        Ok(())
    } else {
        Err(AppError::new(
            "validation",
            format!("{LABEL} CSV header does not match the app's history export"),
        )
        .with_hint(format!(
            "Expected: {}. Import the unedited coinos-history CSV from the coinos v3 app.",
            HEADER
                .map(|h| if h.is_empty() {
                    "Net (<currency> at the time)"
                } else {
                    h
                })
                .join(",")
        )))
    }
}

fn sats(row: usize, column: &str, value: &str) -> Result<i64, AppError> {
    let digits = value.strip_prefix('-').unwrap_or(value);
    if digits.is_empty() || !digits.bytes().all(|b| b.is_ascii_digit()) {
        return Err(refuse(
            row,
            format!("{column} '{value}' is not a whole number of sats"),
        ));
    }
    value
        .parse::<i64>()
        .ok()
        .filter(|n| n.unsigned_abs() <= 21_000_000 * 100_000_000)
        .ok_or_else(|| refuse(row, format!("{column} '{value}' is out of range")))
}

fn btc(value: i64) -> Result<String, AppError> {
    Ok(dec(&value.unsigned_abs().to_string())?
        .div(&dec("100000000")?, &CTX)
        .map_err(decimal_error)?
        .to_string())
}

/// `YYYY-MM-DD HH:MM:SS` (UTC) as an ISO timestamp.
fn date(row: usize, value: &str) -> Result<String, AppError> {
    let b = value.as_bytes();
    let shaped = b.len() == 19
        && b.iter().enumerate().all(|(i, c)| match i {
            4 | 7 => *c == b'-',
            10 => *c == b' ',
            13 | 16 => *c == b':',
            _ => c.is_ascii_digit(),
        });
    if !shaped {
        return Err(refuse(
            row,
            format!("date '{value}' is not YYYY-MM-DD HH:MM:SS"),
        ));
    }
    Ok(format!("{}T{}Z", &value[..10], &value[11..]))
}

fn hex64(value: &str) -> Option<String> {
    (value.len() == 64 && value.bytes().all(|b| b.is_ascii_hexdigit()))
        .then(|| value.to_ascii_lowercase())
}

fn vtxo(value: &str) -> Option<String> {
    let (txid, vout) = value.split_once(':')?;
    let vout = vout
        .parse::<u32>()
        .ok()
        .filter(|_| !vout.starts_with('+'))?;
    Some(format!("{}:{vout}", hex64(txid)?))
}

/// One read row: booked, held, or counted.
enum Read {
    Book(csv::Row),
    Savings,
    Pending,
    FreeRenewal,
}

fn record(row: &csv::Row, n: usize) -> Result<Read, AppError> {
    if row.rest.is_some() {
        return Err(refuse(n, "has more cells than the header".into()));
    }
    let cell = |i: usize| -> Result<String, AppError> {
        row.data
            .get(row.headers[i].as_str())
            .and_then(Json::as_str)
            .map(str::to_owned)
            .ok_or_else(|| refuse(n, "has fewer cells than the header".into()))
    };
    let account = cell(1)?;
    let kind = cell(2)?;
    let rail = cell(3)?;
    let savings_label = SAVINGS.contains(&account.as_str());
    if !savings_label && !SPENDING.contains(&account.as_str()) {
        return Err(refuse(
            n,
            format!(
                "Account '{account}' is neither Savings nor Spending in any language the app ships"
            ),
        ));
    }
    // The app writes Savings rows as on-chain sends and receives only; no
    // Spending type has that shape.
    let savings_shape = rail == "onchain" && matches!(kind.as_str(), "send" | "receive");
    if savings_label != savings_shape {
        return Err(refuse(
            n,
            format!("Account '{account}' does not fit a {kind} row on rail {rail}"),
        ));
    }
    if savings_label {
        return Ok(Read::Savings);
    }
    let Some((inbound, label, rails, reference)) = spending(&kind) else {
        return Err(refuse(n, format!("unknown Spending type '{kind}'")));
    };
    if !rails.contains(&rail.as_str()) {
        return Err(refuse(n, format!("a {kind} row on rail '{rail}'")));
    }
    let status = cell(8)?;
    match status.as_str() {
        "complete" => (),
        "pending" => return Ok(Read::Pending),
        other => return Err(refuse(n, format!("unknown status '{other}'"))),
    }
    let occurred = date(n, &cell(0)?)?;
    let amount = sats(n, "Amount (sats)", &cell(4)?)?;
    let fee = sats(n, "Fee (sats)", &cell(5)?)?;
    let net_sats = sats(n, "Net (sats)", &cell(6)?)?;
    // arkCsvRow: a payment in states no fee and nets its amount; a payment
    // out states its amount negative, its fee apart, and nets both.
    let adds_up = if inbound {
        amount >= 0 && fee == 0 && net_sats == amount
    } else {
        amount <= 0 && fee >= 0 && net_sats == amount - fee && (kind != "refresh" || amount == 0)
    };
    if !adds_up {
        return Err(refuse(n, format!("{kind} states Amount {amount}, Fee {fee} and Net {net_sats}, which do not add up as the app writes them")));
    }
    if net_sats == 0 {
        if kind == "refresh" {
            // A free renewal the user asked for: the app lists it, nothing moved.
            return Ok(Read::FreeRenewal);
        }
        return Err(refuse(n, format!("{kind} moves nothing")));
    }
    let given = cell(9)?;
    let mut raw = serde_json::Map::new();
    let mut payment_hash = None;
    let mut invoice_network = None;
    let identity = match reference {
        Ref::Txid => {
            let txid = hex64(&given)
                .ok_or_else(|| refuse(n, format!("{kind} names no transaction id")))?;
            raw.insert("txid".into(), json!(txid));
            Some(txid)
        }
        Ref::Round => {
            let txid = hex64(&given)
                .ok_or_else(|| refuse(n, format!("{kind} names no transaction id")))?;
            raw.insert("ark_round_txid".into(), json!(txid));
            // `read` numbers rows identical in all of this.
            Some(format!("{txid}:{occurred}:{fee}"))
        }
        Ref::Vtxo { optional } => match vtxo(&given) {
            Some(id) => {
                raw.insert("vtxo_id".into(), json!(id));
                Some(id)
            }
            None if given.is_empty() && optional => None,
            None => return Err(refuse(n, format!("{kind} names no Ark coin ('{given}')"))),
        },
        Ref::Lightning => {
            let stated = if given.is_empty() {
                None
            } else {
                Some(hex64(&given).ok_or_else(|| {
                    refuse(n, format!("{kind} names no payment hash ('{given}')"))
                })?)
            };
            // The invoice is read for its payment hash and network only and
            // never kept.
            let invoice = crate::identify::decode_invoice(&cell(11)?);
            invoice_network = invoice.as_ref().map(|i| i.network);
            let invoiced = invoice.map(|i| i.payment_hash);
            if let (Some(stated), Some(invoiced)) = (&stated, &invoiced) {
                if stated != invoiced {
                    return Err(refuse(
                        n,
                        format!("{kind} names a payment hash its invoice does not"),
                    ));
                }
            }
            payment_hash = stated.or(invoiced);
            payment_hash.clone()
        }
    };
    // `To` is kept only when it is an on-chain address: an Ark address,
    // Lightning address, LNURL or npub never is. Its network is checked
    // against the book's (`check_networks`).
    let to = cell(10)?;
    let address = (!to.is_empty() && crate::identify::address_script(&to).is_some())
        .then(|| {
            to.parse::<bitcoin::Address<bitcoin::address::NetworkUnchecked>>()
                .ok()
        })
        .flatten();
    if address.is_some() {
        raw.insert("address".into(), json!(to));
    }
    raw.insert("source".into(), json!("coinosv3_csv"));
    raw.insert("account".into(), json!("spending"));
    raw.insert("type".into(), json!(kind));
    raw.insert("rail".into(), json!(rail));
    raw.insert("amount_sats".into(), json!(amount));
    raw.insert("fee_sats".into(), json!(fee));
    raw.insert("net_sats".into(), json!(net_sats));
    let held = kind == "spent-elsewhere";
    let (external, anonymous) = match identity {
        Some(reference) => (format!("coinosv3:{kind}:{reference}"), false),
        None => (format!("coinosv3:{kind}:{occurred}:{net_sats}"), true),
    };
    let description = if held {
        "coinos v3 coin spent elsewhere (details not synced)".to_owned()
    } else {
        format!("coinos v3 {kind}")
    };
    Ok(Read::Book(csv::Row {
        headers: vec![],
        original: None,
        data: json!({
            "txid": external,
            "occurred_at": occurred,
            "confirmed_at": occurred,
            "direction": if inbound { "inbound" } else { "outbound" },
            "asset": "BTC",
            "amount": btc(if kind == "refresh" { 0 } else { amount })?,
            "fee": btc(fee)?,
            "kind": label,
            "description": description,
            "payment_hash": payment_hash,
            "payment_hash_source": payment_hash.as_ref().map(|_| "importer"),
            "raw_json": config::stored_json(&Json::Object(raw)),
            MARK: {
                "hold": held.then_some(SPENT_ELSEWHERE),
                "anonymous": anonymous,
                "row": n,
                "type": kind,
                "sats": net_sats,
                "invoice_network": invoice_network,
                "address": address.is_some().then_some(to),
            },
        }),
        rest: None,
    }))
}

/// The rows to book from `file` and the rows left out, refusing the whole
/// file on any row it cannot read.
pub(super) fn read(file: &str) -> Result<(Vec<csv::Row>, Skipped), AppError> {
    read_text(&csv::read_text(file)?)
}

/// [`read`] over a history that is already decoded.
pub(super) fn read_text(text: &str) -> Result<(Vec<csv::Row>, Skipped), AppError> {
    check_header(text)?;
    let mut skipped = Skipped::default();
    let mut rows: Vec<csv::Row> = Vec::new();
    let mut seen: BTreeMap<String, usize> = BTreeMap::new();
    let mut renewals: BTreeMap<String, usize> = BTreeMap::new();
    let mut numbers = Vec::new();
    // What a row says, without where the file says it.
    let same = |data: &Json| {
        let mut data = data.clone();
        data[MARK]["row"] = Json::Null;
        data
    };
    for (index, row) in csv::rows(text)?.iter().enumerate() {
        let n = index + 1;
        let row = match record(row, n)? {
            Read::Book(row) => row,
            Read::Savings => {
                skipped.savings += 1;
                continue;
            }
            Read::Pending => {
                skipped.pending += 1;
                continue;
            }
            Read::FreeRenewal => {
                skipped.free_renewal += 1;
                continue;
            }
        };
        let mut row = row;
        let mut id = row.data["txid"].as_str().unwrap_or_default().to_owned();
        if row.data[MARK]["type"] == "refresh" {
            // Each of these is a paid renewal of its own coin, even when it
            // says exactly what another says (one round, one instant, one
            // fee): numbered in file order among those alike, so the same or
            // a newer export numbers them alike again.
            let alike = renewals.entry(id.clone()).or_insert(0usize);
            id = format!("{id}:{alike}");
            *alike += 1;
            row.data["txid"] = json!(id);
        }
        if let Some(&earlier) = seen.get(&id) {
            // Two rows without a reference cannot be told apart; two with
            // one are one movement only when they say exactly the same.
            if same(&rows[earlier].data) != same(&row.data)
                || row.data[MARK]["anonymous"] == json!(true)
            {
                return Err(refuse(
                    n,
                    format!("repeats {id} of row {}", numbers[earlier]),
                ));
            }
            skipped.duplicate += 1;
            continue;
        }
        seen.insert(id, rows.len());
        numbers.push(n);
        rows.push(row);
    }
    Ok((rows, skipped))
}

/// What an export would import, read locally and checked against the book's
/// network, for the desktop's Coinos setup plan: nothing is written.
pub struct Plan {
    /// Rows an import would store, held ones included.
    pub rows: i64,
    /// Rows stored excluded for review (`spent-elsewhere`).
    pub held: i64,
    /// Rows left out, by reason (the import's `coinosv3_skipped`).
    pub skipped: Py,
    pub savings: i64,
    /// The on-chain rows (board, offboard, exit): txid, direction, time and
    /// amount in BTC.
    pub chain: Vec<[String; 4]>,
}

pub(super) fn plan(conn: &Connection, profile: &str, file: &str) -> Result<Plan, AppError> {
    let (rows, skipped) = read(file)?;
    check_networks(markers::book_network(conn, profile)?, &rows)?;
    let text = |row: &Json, key: &str| row[key].as_str().unwrap_or_default().to_owned();
    let chain = rows
        .iter()
        .filter_map(|row| {
            let raw: Json = serde_json::from_str(row.data["raw_json"].as_str()?).ok()?;
            let txid = raw["txid"].as_str()?.to_owned();
            Some([
                txid,
                text(&row.data, "direction"),
                text(&row.data, "occurred_at"),
                text(&row.data, "amount"),
            ])
        })
        .collect();
    Ok(Plan {
        rows: rows.len() as i64,
        held: rows.iter().filter(|row| hold(&row.data).is_some()).count() as i64,
        skipped: skipped.envelope(),
        savings: skipped.savings,
        chain,
    })
}

/// The hold reason a read row carries.
pub(super) fn hold(row: &Json) -> Option<&'static str> {
    (row[MARK]["hold"].as_str() == Some(SPENT_ELSEWHERE)).then_some(SPENT_ELSEWHERE)
}

/// The tags of a held row: the shared review tag and its reason.
pub(super) fn tags(reason: &str) -> [(String, String); 2] {
    let label = if reason == POSSIBLE_DUPLICATE {
        "coinos v3 possible duplicate receive"
    } else {
        "coinos v3 coin spent elsewhere"
    };
    [
        ("coinosv3-review".into(), "coinos v3 review".into()),
        (
            format!("coinosv3-{}", reason.replace('_', "-")),
            label.into(),
        ),
    ]
}

/// Marks a stored row as this importer's own (custody's
/// [`COINOSV3_IMPORT_MARK`]): `normalize` strips the key from every input,
/// so only this import writes it.
pub(super) fn stamp(record: &mut Record) -> Result<(), AppError> {
    let raw = with_learned(
        &string(&record.fields, "raw_json"),
        &json!({ COINOSV3_IMPORT_MARK: "coinosv3_csv" }),
        &[COINOSV3_IMPORT_MARK],
        &[],
    )?;
    record.fields.insert("raw_json".into(), Sql::Text(raw));
    Ok(())
}

/// Refuses the file at the first row whose invoice or on-chain `To` belongs
/// to another network than the book's (mainnet in a book without a network
/// binding), as `network::guard_import` refuses another environment.
pub(super) fn check_networks(network: bitcoin::Network, rows: &[csv::Row]) -> Result<(), AppError> {
    let book = match network {
        bitcoin::Network::Bitcoin => "main",
        bitcoin::Network::Testnet => "test",
        bitcoin::Network::Signet => "signet",
        bitcoin::Network::Regtest => "regtest",
        _ => "unsupported",
    };
    let mismatch = |row: &Json, what: String| {
        AppError::new(
            "book_network_mismatch",
            format!(
                "{LABEL} CSV row {}: {} {what}, but the book is {book}",
                row[MARK]["row"], row[MARK]["type"].as_str().unwrap_or_default()
            ),
        )
        .with_hint("Import the export into a book of the network the coinos v3 app ran on. Existing history cannot be relabeled.")
    };
    for row in rows {
        let row = &row.data;
        if let Some(invoice) = row[MARK]["invoice_network"].as_str() {
            if invoice != book {
                return Err(mismatch(row, format!("names a {invoice} invoice")));
            }
        }
        if let Some(address) = row[MARK]["address"].as_str() {
            let on_network = address
                .parse::<bitcoin::Address<bitcoin::address::NetworkUnchecked>>()
                .is_ok_and(|a| a.is_valid_for_network(network));
            if !on_network {
                return Err(mismatch(row, "pays an address of another network".into()));
            }
        }
    }
    Ok(())
}

/// Holds each Lightning receipt of this file that may be an Ark receive an
/// earlier export stored, told again: once the device syncs, the app folds a
/// coin's `receive` into the `ln-receive` that delivered it, so a newer
/// export lists only the `ln-receive` (by payment hash, maybe at another
/// time). A stored, included Ark-rail `receive` of this wallet with the same
/// amount, inside this file's dates and absent from it, makes the receipt a
/// possible duplicate: stored excluded and tagged, its description naming
/// that receive. Nothing is merged or deleted.
pub(super) fn hold_possible_duplicates(
    conn: &Connection,
    wallet: &str,
    rows: &[csv::Row],
    records: &mut [Record],
) -> Result<(), AppError> {
    let second = |at: &str| at.get(..19).unwrap_or(at).replace(' ', "T");
    let dates: Vec<String> = rows
        .iter()
        .filter_map(|row| row.data["occurred_at"].as_str().map(second))
        .collect();
    let (Some(first), Some(last)) = (dates.iter().min(), dates.iter().max()) else {
        return Ok(());
    };
    let listed: std::collections::BTreeSet<&str> = rows
        .iter()
        .filter_map(|row| row.data["txid"].as_str())
        .collect();
    let mut statement = conn
        .prepare(
            "SELECT external_id,occurred_at,raw_json FROM transactions
             WHERE wallet_id=? AND excluded=0 AND external_id LIKE 'coinosv3:receive:%'
             ORDER BY occurred_at,external_id",
        )
        .map_err(database_error)?;
    let stored: Vec<(String, String, i64)> = statement
        .query_map([wallet], |r| {
            Ok((
                r.get::<_, String>(0)?,
                r.get::<_, String>(1)?,
                r.get::<_, Option<String>>(2)?,
            ))
        })
        .map_err(database_error)?
        .collect::<Result<Vec<_>, _>>()
        .map_err(database_error)?
        .into_iter()
        .filter_map(|(id, at, raw)| {
            let raw: Json = serde_json::from_str(raw.as_deref()?).ok()?;
            let ark_receive =
                raw["source"] == "coinosv3_csv" && raw["type"] == "receive" && raw["rail"] == "ark";
            let at = second(&at);
            let candidate = ark_receive
                && !listed.contains(id.as_str())
                && (first.as_str()..=last.as_str()).contains(&at.as_str());
            let amount = raw["amount_sats"].as_i64()?;
            candidate.then_some((id, at, amount))
        })
        .collect();
    for (row, record) in rows.iter().zip(records.iter_mut()) {
        if row.data[MARK]["type"] != "ln-receive" {
            continue;
        }
        let sats = row.data[MARK]["sats"].as_i64();
        let at = second(row.data["occurred_at"].as_str().unwrap_or_default());
        // The nearest in time names it; the earliest of those alike.
        let twin = stored
            .iter()
            .filter(|(_, _, amount)| Some(*amount) == sats)
            .min_by_key(|(_, stored_at, _)| seconds_apart(stored_at, &at));
        if let Some((id, _, _)) = twin {
            record.hold = Some(POSSIBLE_DUPLICATE);
            record.repeats = conn
                .prepare_cached("SELECT id FROM transactions WHERE wallet_id=? AND external_id=?")
                .and_then(|mut found| found.query_map([wallet, id], |r| r.get(0))?.collect())
                .map_err(database_error)?;
            record.fields.insert(
                "description".into(),
                Sql::Text(format!(
                    "coinos v3 ln-receive held: possibly the receive {id} told again"
                )),
            );
        }
    }
    Ok(())
}

/// Seconds between two `YYYY-MM-DDTHH:MM:SS` UTC times.
fn seconds_apart(a: &str, b: &str) -> i64 {
    // Days from the civil date (H. Hinnant's `days_from_civil`).
    let parse = |at: &str| -> i64 {
        let n = |range: std::ops::Range<usize>| -> i64 {
            at.get(range).and_then(|v| v.parse().ok()).unwrap_or(0)
        };
        let (m, d) = (n(5..7), n(8..10));
        let y = n(0..4) - i64::from(m <= 2);
        let era = y.div_euclid(400);
        let yoe = y - era * 400;
        let doy = (153 * (m + if m > 2 { -3 } else { 9 }) + 2) / 5 + d - 1;
        let days = era * 146_097 + yoe * 365 + yoe / 4 - yoe / 100 + doy - 719_468;
        days * 86_400 + n(11..13) * 3_600 + n(14..16) * 60 + n(17..19)
    };
    (parse(a) - parse(b)).abs()
}

/// The import result's coinos v3 keys: the rows left out (also counted in
/// `skipped`), the rows held for review by reason, and the step for Savings
/// rows.
pub(super) fn envelope(outcome: &mut Py, skipped: &Skipped) {
    let reasons: Vec<String> = match kassiber_envelope::get(outcome, "inserted_records") {
        Some(Py::List(items)) => items
            .iter()
            .filter_map(|item| match kassiber_envelope::get(item, "review") {
                Some(Py::Str(reason)) => (reason.as_str())
                    .filter(|reason| !inbox::HOLDS.contains(reason))
                    .map(str::to_owned),
                _ => None,
            })
            .collect(),
        _ => Vec::new(),
    };
    let held = reasons.len() as i64;
    let duplicates = reasons.iter().filter(|r| *r == POSSIBLE_DUPLICATE).count() as i64;
    let elsewhere = held - duplicates;
    if let Some(Py::Int(count)) = kassiber_envelope::get(outcome, "skipped").cloned() {
        kassiber_envelope::set(outcome, "skipped", Py::Int(count + skipped.total()));
    }
    if skipped.total() > 0 {
        kassiber_envelope::set(outcome, "coinosv3_skipped", skipped.envelope());
    }
    let mut warnings = Vec::new();
    if held > 0 {
        kassiber_envelope::set(outcome, "coinosv3_held", Py::from(held));
    }
    if duplicates > 0 {
        kassiber_envelope::set(
            outcome,
            "coinosv3_possible_duplicates",
            Py::from(duplicates),
        );
        warnings.push(s(format!("Held {duplicates} coinos v3 Lightning receipt(s) out of accounting for review (tagged coinosv3-review and coinosv3-possible-duplicate): each may be an Ark receive an earlier export listed, which the app has since folded into the Lightning receipt. Each row's description names that receive. Compare the two, then exclude one and run `kassiber metadata include` on the other; nothing was merged or deleted.")));
    }
    if elsewhere > 0 {
        let held = elsewhere;
        warnings.push(s(format!("Held {held} coinos v3 row(s) the app lists as spent elsewhere (\"details not synced\") out of accounting for review (tagged coinosv3-review and coinosv3-spent-elsewhere): the Ark server reported those coins spent, but no movement in the export says where they went. Find the payment (another device, a restore), and run `kassiber metadata include` only once it is confirmed.")));
    }
    if skipped.pending > 0 {
        warnings.push(s(format!(
            "Skipped {} pending coinos v3 row(s); import a later export once they complete.",
            skipped.pending
        )));
    }
    if !warnings.is_empty() {
        kassiber_envelope::set(outcome, "warnings", Py::List(warnings));
    }
    if let Some(step) = skipped.next_step() {
        kassiber_envelope::set(outcome, "next_step", s(step));
    }
}
