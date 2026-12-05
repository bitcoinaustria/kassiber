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
//! movement explaining it (`spent-elsewhere`) is held for review. The
//! `Invoice` column (a full BOLT11) and the fiat column are dropped; a
//! Lightning row keeps only the payment hash.
use super::*;
use kassiber_custody::evidence::COINOSV3_IMPORT_MARK;

/// The row field carrying what the import needs beyond the normalized
/// record. It never reaches the stored `raw_json`.
pub(super) const MARK: &str = "_coinosv3";
/// Hold reason of a `spent-elsewhere` row (stored excluded, tagged).
pub(super) const SPENT_ELSEWHERE: &str = "spent_elsewhere";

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
    let net = sats(n, "Net (sats)", &cell(6)?)?;
    // arkCsvRow: a payment in states no fee and nets its amount; a payment
    // out states its amount negative, its fee apart, and nets both.
    let adds_up = if inbound {
        amount >= 0 && fee == 0 && net == amount
    } else {
        amount <= 0 && fee >= 0 && net == amount - fee && (kind != "refresh" || amount == 0)
    };
    if !adds_up {
        return Err(refuse(n, format!("{kind} states Amount {amount}, Fee {fee} and Net {net}, which do not add up as the app writes them")));
    }
    if net == 0 {
        if kind == "refresh" {
            // A free renewal the user asked for: the app lists it, nothing moved.
            return Ok(Read::FreeRenewal);
        }
        return Err(refuse(n, format!("{kind} moves nothing")));
    }
    let given = cell(9)?;
    let mut raw = serde_json::Map::new();
    let mut payment_hash = None;
    let identity = match reference {
        Ref::Txid | Ref::Round => {
            let txid = hex64(&given)
                .ok_or_else(|| refuse(n, format!("{kind} names no transaction id")))?;
            raw.insert(
                (if reference == Ref::Txid {
                    "txid"
                } else {
                    "ark_round_txid"
                })
                .into(),
                json!(txid),
            );
            Some(txid)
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
            // The invoice is read for its payment hash only and never kept.
            let invoiced = crate::identify::decode_invoice(&cell(11)?).map(|i| i.payment_hash);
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
    // Lightning address, LNURL or npub never is.
    let to = cell(10)?;
    if !to.is_empty() && crate::identify::address_script(&to).is_some() {
        raw.insert("address".into(), json!(to));
    }
    raw.insert("source".into(), json!("coinosv3_csv"));
    raw.insert("account".into(), json!("spending"));
    raw.insert("type".into(), json!(kind));
    raw.insert("rail".into(), json!(rail));
    raw.insert("amount_sats".into(), json!(amount));
    raw.insert("fee_sats".into(), json!(fee));
    raw.insert("net_sats".into(), json!(net));
    let held = kind == "spent-elsewhere";
    let (external, anonymous) = match identity {
        Some(reference) => (format!("coinosv3:{kind}:{reference}"), false),
        None => (format!("coinosv3:{kind}:{occurred}:{net}"), true),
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
            MARK: {"hold": held.then_some(SPENT_ELSEWHERE), "anonymous": anonymous},
        }),
        rest: None,
    }))
}

/// The rows to book from `file` and the rows left out, refusing the whole
/// file on any row it cannot read.
pub(super) fn read(file: &str) -> Result<(Vec<csv::Row>, Skipped), AppError> {
    let text = csv::read_sig(file)?;
    check_header(&text)?;
    let mut skipped = Skipped::default();
    let mut rows: Vec<csv::Row> = Vec::new();
    let mut seen: BTreeMap<String, usize> = BTreeMap::new();
    let mut numbers = Vec::new();
    for (index, row) in csv::rows(&text)?.iter().enumerate() {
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
        let id = row.data["txid"].as_str().unwrap_or_default().to_owned();
        if let Some(&earlier) = seen.get(&id) {
            // Two rows without a reference cannot be told apart; two with
            // one are one movement only when they say exactly the same.
            if rows[earlier].data != row.data || row.data[MARK]["anonymous"] == json!(true) {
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

/// The hold reason a read row carries.
pub(super) fn hold(row: &Json) -> Option<&'static str> {
    (row[MARK]["hold"].as_str() == Some(SPENT_ELSEWHERE)).then_some(SPENT_ELSEWHERE)
}

/// The tags of a held row: the shared review tag and its reason.
pub(super) fn tags(reason: &str) -> [(String, String); 2] {
    [
        ("coinosv3-review".into(), "coinos v3 review".into()),
        (
            format!("coinosv3-{}", reason.replace('_', "-")),
            "coinos v3 coin spent elsewhere".into(),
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

/// The import result's coinos v3 keys: the rows left out (also counted in
/// `skipped`), the rows held for review, and the step for Savings rows.
pub(super) fn envelope(outcome: &mut Py, skipped: &Skipped) {
    let held = match kassiber_envelope::get(outcome, "inserted_records") {
        Some(Py::List(items)) => items
            .iter()
            .filter(|item| kassiber_envelope::get(item, "review").is_some())
            .count() as i64,
        _ => 0,
    };
    if let Some(Py::Int(count)) = kassiber_envelope::get(outcome, "skipped").cloned() {
        kassiber_envelope::set(outcome, "skipped", Py::Int(count + skipped.total()));
    }
    if skipped.total() > 0 {
        kassiber_envelope::set(outcome, "coinosv3_skipped", skipped.envelope());
    }
    let mut warnings = Vec::new();
    if held > 0 {
        kassiber_envelope::set(outcome, "coinosv3_held", Py::from(held));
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
