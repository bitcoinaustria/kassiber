//! River's local Bitcoin Activity and Account Activity exports.
use super::*;

pub(in crate::file_import) const CSV_LAYOUTS: crate::file_import::signatures::Layouts = &[&[
    "date",
    "sent amount",
    "sent currency",
    "received amount",
    "received currency",
]];

const REQUIRED: &[&str] = &[
    "Date",
    "Sent Amount",
    "Sent Currency",
    "Received Amount",
    "Received Currency",
];

// Only folds that can contribute to these ASCII column names are relevant.
// Rust's lowercase covers ordinary case mappings; Python casefold also folds
// long-s and the Latin presentation ligatures into ASCII sequences.
pub(super) fn column(key: &str) -> String {
    let folded = if key.is_ascii() {
        key.to_ascii_lowercase()
    } else {
        kassiber_pytext::lower(key)
            .replace('ſ', "s")
            .replace('ß', "ss")
            .replace('ﬀ', "ff")
            .replace('ﬁ', "fi")
            .replace('ﬂ', "fl")
            .replace('ﬃ', "ffi")
            .replace('ﬄ', "ffl")
            .replace(['ﬅ', 'ﬆ'], "st")
    };
    folded
        .split(|c: char| kassiber_pytext::is_space(u32::from(c)))
        .filter(|s| !s.is_empty())
        .collect::<Vec<_>>()
        .join(" ")
}
/// Whether every comma only groups thousands. `0,01` and `12,50` are a decimal
/// comma, and a lone `1,234` can be either unless the column holds whole
/// numbers. Without its comma the first would be a hundred times the amount.
pub(super) fn grouped(text: &str, integers: bool) -> bool {
    let digits = |part: &str| part.bytes().all(|b| b.is_ascii_digit());
    let (whole, cents) = match text.split_once('.') {
        Some((whole, cents)) => (whole, Some(cents)),
        None => (text, None),
    };
    let mut groups = whole.trim_start_matches(['+', '-']).split(',');
    let first = groups.next().unwrap_or_default();
    let groups: Vec<_> = groups.collect();
    (1..=3).contains(&first.len())
        && digits(first)
        && !first.starts_with('0')
        && groups.iter().all(|part| part.len() == 3 && digits(part))
        && cents.is_none_or(digits)
        && (integers || cents.is_some() || groups.len() > 1)
}
fn clean_decimal(raw: &str, integers: bool) -> Result<Option<String>, AppError> {
    let mut text = kassiber_pytext::strip(raw).to_owned();
    let negative = text.starts_with('(') && text.ends_with(')');
    if negative {
        text = kassiber_pytext::strip(&text[1..text.len() - 1]).into();
    }
    for symbol in [
        "$", "€", "£", "CHF", "USD", "EUR", "GBP", "LBTC", "BTC", "XBT",
    ] {
        text = text.replace(symbol, "");
    }
    text = text.replace(' ', "");
    text = kassiber_pytext::strip(&text).into();
    if text.contains(',') {
        if !grouped(&text, integers) {
            return Err(AppError::new(
                "validation",
                "An amount uses a decimal comma, or a comma that could be one",
            )
            .with_hint(
                "Import the file as the provider exports it. Saving it in a spreadsheet can change its numbers.",
            ));
        }
        text = text.replace(',', "");
    }
    if text.is_empty() {
        return Ok(None);
    }
    if negative && !text.starts_with('-') {
        text.insert(0, '-');
    }
    Ok(Some(text))
}
pub(super) fn number(raw: Option<String>) -> Result<Option<PriceNumber>, AppError> {
    parse_number(raw, false)
}
/// A column of whole satoshis, where a comma can only group thousands.
pub(super) fn satoshis(raw: Option<String>) -> Result<Option<PriceNumber>, AppError> {
    parse_number(raw, true)
}
fn parse_number(raw: Option<String>, integers: bool) -> Result<Option<PriceNumber>, AppError> {
    raw.as_deref()
        .map(|raw| clean_decimal(raw, integers))
        .transpose()?
        .flatten()
        .map(|s| PriceNumber::parse(&s))
        .transpose()
}
pub(super) fn abs(n: PriceNumber) -> Result<PriceNumber, AppError> {
    match n {
        PriceNumber::Finite(v) => v.abs(&CTX).map(PriceNumber::Finite).map_err(decimal_error),
        PriceNumber::Special(v) if v.contains("sNaN") => {
            Err(decimal_error(DecimalError::InvalidOperation))
        }
        PriceNumber::Special(v) => Ok(PriceNumber::Special(v.trim_start_matches('-').into())),
    }
}
pub(super) fn zero() -> PriceNumber {
    PriceNumber::Finite(Decimal::zero())
}
pub(super) fn truth(n: &PriceNumber) -> bool {
    !matches!(n, PriceNumber::Finite(v) if v.is_zero())
}
pub(super) fn repr(n: &PriceNumber) -> String {
    match n {
        PriceNumber::Finite(v) => v.to_string(),
        PriceNumber::Special(v) => v.clone(),
    }
}
pub(super) fn positive(n: &PriceNumber) -> Result<bool, AppError> {
    match n {
        PriceNumber::Finite(v) => Ok(v.is_positive()),
        PriceNumber::Special(v) if v.contains("NaN") => {
            Err(decimal_error(DecimalError::InvalidOperation))
        }
        PriceNumber::Special(v) => Ok(!v.starts_with('-')),
    }
}
pub(super) fn arithmetic(
    a: &PriceNumber,
    b: &PriceNumber,
    op: char,
) -> Result<PriceNumber, AppError> {
    use PriceNumber::{Finite, Special};
    if let (Finite(a), Finite(b)) = (a, b) {
        return match op {
            '+' => a.add(b, &CTX),
            '-' => a.sub(b, &CTX),
            '*' => a.mul(b, &CTX),
            '/' => a.div(b, &CTX),
            _ => unreachable!(),
        }
        .map(Finite)
        .map_err(decimal_error);
    }
    let na = repr(a);
    let nb = repr(b);
    if na.contains("sNaN") || nb.contains("sNaN") {
        return Err(decimal_error(DecimalError::InvalidOperation));
    }
    if na.contains("NaN") {
        return Ok(Special(na));
    }
    if nb.contains("NaN") {
        return Ok(Special(nb));
    }
    let ai = na.contains("Infinity");
    let bi = nb.contains("Infinity");
    let an = na.starts_with('-');
    let bn = nb.starts_with('-');
    if op == '*' && (!truth(a) || !truth(b))
        || op == '/' && ai && bi
        || matches!(op, '+' | '-') && ai && bi && (an != bn) == (op == '+')
    {
        return Err(decimal_error(DecimalError::InvalidOperation));
    }
    if op == '/' && bi {
        return Ok(zero());
    }
    let negative = if matches!(op, '*' | '/') {
        an != bn
    } else if ai {
        an
    } else {
        bn != (op == '-')
    };
    Ok(Special(
        if negative { "-Infinity" } else { "Infinity" }.into(),
    ))
}
pub(super) fn nonnegative(n: PriceNumber) -> Result<PriceNumber, AppError> {
    if repr(&n).contains("NaN") {
        return Err(decimal_error(DecimalError::InvalidOperation));
    }
    if !truth(&n) {
        return Ok(zero());
    }
    if !positive(&n)? {
        return Err(AppError::new(
            "validation",
            "Sale fee exceeds the gross proceeds",
        ));
    }
    Ok(n)
}
fn kind(tag: &str) -> String {
    let tag = kassiber_pytext::lower(kassiber_pytext::strip(tag));
    match tag.as_str() {
        "automatic withdrawal" => "withdrawal".into(),
        "cash deposit" => "cash_deposit".into(),
        "cash withdrawal" => "cash_withdrawal".into(),
        "mining payout" => "mining".into(),
        "referral reward" => "income".into(),
        "bitcoin interest on cash" => "interest".into(),
        "" => "river_activity".into(),
        _ => tag.replace(' ', "_"),
    }
}
pub(super) fn parse(
    rows: Vec<csv::Row>,
    tally: &mut assets::Tally,
) -> Result<Vec<csv::Row>, AppError> {
    super::settlement::check(&rows, &[])?;
    let Some(first) = rows.first() else {
        return Ok(rows);
    };
    let missing = REQUIRED
        .iter()
        .filter(|k| {
            !first
                .data
                .as_object()
                .unwrap()
                .keys()
                .any(|h| column(h) == column(k))
        })
        .copied()
        .collect::<Vec<_>>();
    if !missing.is_empty() {
        return Err(AppError::new(
            "app_error",
            format!(
                "River CSV is missing required columns: {}",
                missing.join(", ")
            ),
        ));
    }
    rows.into_iter()
        .filter_map(|row| {
            let record = record(row);
            if matches!(record, Ok(None)) {
                tally.leave("fiat_only", 1);
            }
            record.transpose()
        })
        .collect()
}
fn record(row: csv::Row) -> Result<Option<csv::Row>, AppError> {
    // The CSV reader has already checked normalized uniqueness.
    let entries: Vec<_> = row
        .headers
        .iter()
        .map(|key| {
            (
                kassiber_pytext::strip(key).to_owned(),
                row.data[key].clone(),
            )
        })
        .collect();
    let get = |names: &[&str]| -> Option<String> {
        names.iter().find_map(|name| {
            let name = column(name);
            entries
                .iter()
                .find(|(k, _)| column(k) == name)
                .and_then(|(_, v)| v.as_str())
                .filter(|v| !v.is_empty())
                .map(str::to_owned)
        })
    };
    let opt = |names: &[&str]| {
        get(names)
            .map(|s| kassiber_pytext::strip(&s).to_owned())
            .filter(|s| !s.is_empty())
    };
    let currency = |name| opt(&[name]).map(|v| asset(&v));
    let sent_currency = currency("Sent Currency");
    let received_currency = currency("Received Currency");
    let fee_currency = currency("Fee Currency");
    let price_currency = currency("Bitcoin Price Currency");
    let btc = |c: &Option<String>| {
        c.as_deref()
            .is_some_and(|v| ["BTC", "XBT", "XXBT"].contains(&v))
    };
    let leg = |name, currency: &Option<String>, is_btc| -> Result<Option<PriceNumber>, AppError> {
        if currency.is_none() || btc(currency) != is_btc {
            return Ok(None);
        }
        number(get(&[name]))?.map(abs).transpose()
    };
    let sent_btc = leg("Sent Amount", &sent_currency, true)?;
    let received_btc = leg("Received Amount", &received_currency, true)?;
    let sent_fiat = leg("Sent Amount", &sent_currency, false)?;
    let received_fiat = leg("Received Amount", &received_currency, false)?;
    let fee_btc = leg("Fee Amount", &fee_currency, true)?
        .filter(truth)
        .unwrap_or_else(zero);
    let fee_fiat = leg("Fee Amount", &fee_currency, false)?
        .filter(truth)
        .unwrap_or_else(zero);
    let price = number(get(&["Bitcoin Price Amount"]))?;
    let reference = opt(&["Transaction ID", "Reference Code"]);
    let tag = opt(&["Tag", "Transaction Type"]);
    let transaction_type = opt(&["Transaction Type"]).or_else(|| tag.clone());
    if matches!(
        column(transaction_type.as_deref().unwrap_or_default()).as_str(),
        "cancelled"
            | "canceled"
            | "reversed"
            | "refunded"
            | "expired"
            | "rejected"
            | "failed"
            | "pending"
    ) {
        return Err(AppError::new(
            "validation",
            "River transaction is not settled",
        ));
    }
    // Both BTC legs on one row is ambiguous: it never becomes a movement.
    let one_sided = sent_btc.is_some() != received_btc.is_some();
    let (direction, amount, value, cash, kind) = if let Some(amount) = received_btc {
        if let Some(fiat) = &sent_fiat {
            (
                "inbound",
                amount,
                Some(arithmetic(fiat, &fee_fiat, '+')?),
                true,
                "buy".into(),
            )
        } else {
            let value = price
                .as_ref()
                .map(|p| arithmetic(&amount, p, '*'))
                .transpose()?;
            (
                "inbound",
                amount,
                value,
                false,
                kind(transaction_type.as_deref().unwrap_or_default()),
            )
        }
    } else if let Some(amount) = sent_btc {
        if let Some(fiat) = &received_fiat {
            (
                "outbound",
                amount,
                Some(nonnegative(arithmetic(fiat, &fee_fiat, '-')?)?),
                true,
                "sell".into(),
            )
        } else {
            let value = price
                .as_ref()
                .map(|p| arithmetic(&amount, p, '*'))
                .transpose()?;
            (
                "outbound",
                amount,
                value,
                false,
                kind(transaction_type.as_deref().unwrap_or_default()),
            )
        }
    } else {
        return Ok(None);
    };
    // Account Activity states a signed settlement total separately
    // from the two principal legs. Bitcoin-only transfers can instead
    // carry an estimated market value, which is not an execution.
    if cash {
        let inbound = direction == "inbound";
        let (unit, gross) = if inbound {
            (&sent_currency, &sent_fiat)
        } else {
            (&received_currency, &received_fiat)
        };
        let invalid = || {
            AppError::new(
                "validation",
                "River trade has conflicting type, amounts, currency or price",
            )
        };
        let unit = unit.as_deref().ok_or_else(invalid)?;
        let gross = gross.as_ref().ok_or_else(invalid)?;
        let action = column(transaction_type.as_deref().unwrap_or_default());
        let valid = match action.as_str() {
            "" | "trade" | "exchange" => true,
            "buy" | "purchase" | "bitcoin purchase" | "recurring buy" | "buy bitcoin" => inbound,
            "sell" | "sale" | "bitcoin sale" | "sell bitcoin" => !inbound,
            _ => false,
        };
        if !valid
            || !matches!(gross, PriceNumber::Finite(n) if n.is_positive())
            || (truth(&fee_fiat) && fee_currency.as_deref() != Some(unit))
            || (fee_currency.is_none() && number(get(&["Fee Amount"]))?.as_ref().is_some_and(truth))
        {
            return Err(invalid());
        }
        if let Some(price) = &price {
            if price_currency.as_deref().is_some_and(|c| c != unit)
                || !settlement::agrees(&amount, price, gross, unit)?
            {
                return Err(invalid());
            }
        }
        if let Some(total) = number(get(&["Total Amount"]))? {
            if currency("Total Currency").as_deref() != Some(unit)
                || positive(&total)? == inbound
                || truth(&arithmetic(
                    &abs(total)?,
                    value.as_ref().ok_or_else(invalid)?,
                    '-',
                )?)
            {
                return Err(invalid());
            }
        }
    }
    let rate = match &value {
        Some(value) if positive(&amount)? => Some(arithmetic(value, &amount, '/')?),
        _ => price,
    };
    let fiat_currency = if sent_fiat.is_some() {
        sent_currency
    } else if received_fiat.is_some() {
        received_currency
    } else {
        price_currency
    };
    let source = opt(&["Source"]);
    let destination = opt(&["Destination"]);
    let method = opt(&["Method"]);
    let payment_hash = get(&["Payment Hash", "payment_hash"]).and_then(|v| hash(&v));
    // The other side of a one-sided BTC movement: what it says about the
    // rail. A Bitcoin address is on chain; a withdrawal's is kept for the
    // exchange-transfer links to check against the receipt.
    let other = if direction == "outbound" {
        destination.as_deref()
    } else {
        source.as_deref()
    }
    .filter(|_| !cash);
    let on_chain = other.is_some_and(markers::bitcoin_address);
    // An untagged one-sided row whose address shows a deposit or withdrawal
    // takes that kind once the address is checked against the book's
    // network (`markers::apply`); otherwise it stays `river_activity`.
    let movement = (on_chain && one_sided && transaction_type.is_none()).then(|| {
        if direction == "outbound" {
            "withdrawal"
        } else {
            "deposit"
        }
    });
    let lightning = payment_hash.is_none()
        && other.is_some_and(|o| !on_chain && markers::lightning_destination(o));
    let description = [
        transaction_type.as_deref(),
        method.as_deref(),
        source.as_deref(),
        destination.as_deref(),
    ]
    .into_iter()
    .flatten()
    .collect::<Vec<_>>()
    .join(" - ");
    let description = if description.is_empty() {
        "Imported from River".into()
    } else {
        description
    };
    let occurred_at = get(&["Date"]);
    let sanitized = Json::Object(entries.into_iter().collect());
    let other = other.filter(|_| on_chain).map(str::to_owned);
    let mut row = csv::Row {
        original: None,
        headers: vec![],
        rest: None,
        data: json!({
            "txid": reference, "occurred_at": occurred_at, "direction": direction, "asset":"BTC",
            "amount":repr(&amount), "fee":repr(&fee_btc), "fiat_rate":rate.as_ref().map(repr), "fiat_value":value.as_ref().map(repr), "fiat_currency":fiat_currency,
            "pricing_source_kind":if cash { Some("exchange_execution") } else if value.is_some() { Some("fmv_provider") } else { None },
            "pricing_provider":"River", "pricing_pair":fiat_currency.as_ref().map(|c| format!("BTC-{c}")), "pricing_method":"river_csv", "pricing_external_ref":reference,
            "pricing_quality":if cash { Some("exact") } else if value.is_some() { Some("provider_sample") } else { None },
            "kind":kind, "description":description, "counterparty":if direction == "outbound" { destination } else { source },
            "payment_hash":payment_hash, "payment_hash_source":payment_hash.as_ref().map(|_| "importer"),
            "_river_tag":tag,"_river_description":description, "raw_json":config::stored_json(&sanitized)
        }),
    };
    if let Some(address) = other.as_deref() {
        if direction == "outbound" {
            markers::hand(&mut row.data, markers::ADDRESS, address);
        }
        if let Some(movement) = movement {
            markers::hand(&mut row.data, markers::MOVEMENT, movement);
            markers::hand(&mut row.data, markers::MOVEMENT_ADDRESS, address);
        }
    }
    if lightning {
        markers::hand(&mut row.data, markers::RAIL, "lightning");
    }
    Ok(Some(row))
}

pub(super) fn metadata(
    conn: &Connection,
    scope: (&str, &str),
    wallet: &str,
    rows: &[csv::Row],
    ids: &mut Ids<'_>,
    result: &mut Vec<(&str, Py)>,
    invalidated: bool,
) -> Result<(), AppError> {
    let (profile, workspace) = scope;
    let mut notes = 0;
    let mut tags = 0;
    let mut created = 0;
    for row in rows {
        let row = &row.data;
        let external = text(row, "txid");
        if external.is_empty() {
            continue;
        }
        let existing:Option<(String,Option<String>)>=conn.query_row("SELECT id,note FROM transactions WHERE profile_id=? AND wallet_id=? AND external_id=? ORDER BY created_at DESC LIMIT 1",[profile,wallet,&external],|r|Ok((r.get(0)?,r.get(1)?))).optional().map_err(database_error)?;
        let Some((id, note)) = existing else { continue };
        if let Some(description) = optional(row, "_river_description")
            .filter(|_| note.as_ref().is_none_or(String::is_empty))
        {
            conn.execute(
                "UPDATE transactions SET note=? WHERE id=?",
                [description, id.clone()],
            )
            .map_err(database_error)?;
            notes += 1;
        }
        if let Some(kind) = optional(row, "_river_tag") {
            let code = kassiber_pytext::lower(&format!("river:{kind}")).replace(' ', "_");
            let tag: Option<String> = conn
                .query_row(
                    "SELECT id FROM tags WHERE profile_id=? AND code=?",
                    [profile, &code],
                    |r| r.get(0),
                )
                .optional()
                .map_err(database_error)?;
            let tag = match tag {
                Some(id) => id,
                None => {
                    let id = ids.next(conn)?;
                    conn.execute("INSERT INTO tags(id,workspace_id,profile_id,code,label,created_at) VALUES(?,?,?,?,?,?)",params![id,workspace,profile,code,kind,ids.time(conn)?]).map_err(database_error)?;
                    created += 1;
                    id
                }
            };
            tags += conn
                .execute(
                    "INSERT OR IGNORE INTO transaction_tags(transaction_id,tag_id) VALUES(?,?)",
                    [id, tag],
                )
                .map_err(database_error)? as i64;
        }
    }
    result.extend([
        ("river_notes_set", Py::from(notes)),
        ("river_tags_added", Py::from(tags)),
        ("river_tags_created", Py::from(created)),
    ]);
    if !invalidated && (notes > 0 || tags > 0) {
        invalidate_journals(conn, profile)?;
        result
            .iter_mut()
            .find(|(k, _)| *k == "journal_invalidated")
            .unwrap()
            .1 = Py::Bool(true);
    }
    Ok(())
}

#[test]
fn a_decimal_comma_is_refused_and_never_dropped() {
    let read = |raw: &str| number(Some(raw.into())).map(|n| n.map(|n| repr(&n)));
    for (raw, value) in [
        ("0.01", "0.01"),
        ("$1,234.50", "1234.50"),
        ("(1,234,567)", "-1234567"),
        ("-1 234.5 EUR", "-1234.5"),
    ] {
        assert_eq!(read(raw).unwrap().as_deref(), Some(value), "{raw}");
    }
    assert!(read(" ").unwrap().is_none());
    let sats = satoshis(Some("1,234".into())).unwrap().unwrap();
    assert_eq!(repr(&sats), "1234");
    assert!(satoshis(Some("0,01".into())).is_err());
    // Without its comma the first of these is one bitcoin.
    for raw in [
        "0,01", "-0,01", "0,010", "12,50", "1.234,50", "1,234", "1,23,456", "1,2345", ",5", "$0,01",
    ] {
        assert!(read(raw).is_err(), "{raw}");
    }
}

/// Every reader that shares [`number`] refuses the file, whatever the cell.
#[test]
fn no_reader_turns_a_cent_of_a_bitcoin_into_one() {
    let rows = |text: &str| csv::rows(text).unwrap();
    let river = "Date,Sent Amount,Sent Currency,Received Amount,Received Currency,Fee Amount,Fee Currency,Tag\n2024-05-01 10:00:00,100,EUR,AMOUNT,BTC,1,EUR,Buy\n";
    let strike = "Reference,Date & Time (UTC),Transaction Type,Amount EUR,Fee EUR,Amount BTC,Fee BTC,BTC Price,Destination,Description,Transaction Hash,Note\ns,8/22/2024 9:40,Purchase,-101,1,AMOUNT,,10000,,,,\n";
    let twentyone = "id,transaction_date,buy_asset,buy_amount,sell_asset,sell_amount,fee_asset,fee_amount,transaction_type,note\none,01.01.2022 01:02:03,BTC,AMOUNT,EUR,100,EUR,1,trade,purchase\n";
    type Read = fn(Vec<csv::Row>, &mut assets::Tally) -> Result<Vec<csv::Row>, AppError>;
    for (text, parse) in [
        (river, parse as Read),
        (strike, super::strike::parse),
        (twentyone, super::twentyone::parse),
    ] {
        let read = |amount: &str| {
            let rows = rows(&text.replace("AMOUNT", amount));
            parse(rows, &mut Default::default())
        };
        assert_eq!(read("0.01").unwrap().len(), 1);
        let error = read("\"0,01\"").unwrap_err();
        assert!(error.message.contains("decimal comma"), "{}", error.message);
    }
}
