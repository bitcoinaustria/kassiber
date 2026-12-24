//! Read-only platform CSV parsing. A row refusal stays a visible diagnostic.
use super::cross_check::*;
use kassiber_wallets::file_import::{platform_booked_fees, platform_comparison_legs, Format};

pub(super) fn metadata() -> &'static Value {
    static META: std::sync::OnceLock<Value> = std::sync::OnceLock::new();
    META.get_or_init(|| kassiber_pytext::loads(include_str!("cross_check_metadata.json")).unwrap())
}
fn folded(raw: &str) -> String {
    kassiber_pytext::casefold(
        &raw.split(|c: char| kassiber_pytext::is_space(c as u32))
            .filter(|s| !s.is_empty())
            .collect::<Vec<_>>()
            .join(" "),
    )
}
fn cell(record: &[(String, String)], names: &[&str]) -> String {
    for name in names {
        if let Some((_, v)) = record.iter().rev().find(|(k, _)| folded(k) == folded(name)) {
            if !v.is_empty() {
                return v.clone();
            }
        }
    }
    String::new()
}
fn presentation_cell(record: &[(String, String)], names: &[&str]) -> String {
    record
        .iter()
        .find(|(k, v)| {
            names.iter().any(|n| {
                kassiber_pytext::casefold(kassiber_pytext::strip(k)) == kassiber_pytext::casefold(n)
            }) && !kassiber_pytext::strip(v).is_empty()
        })
        .map(|(_, v)| kassiber_pytext::strip(v).to_owned())
        .unwrap_or_default()
}
fn abs(d: Number) -> Result<Number> {
    d.abs()
}
fn number(raw: &str, field: &str, label: &str) -> Result<Option<Number>> {
    let mut text = kassiber_pytext::strip(raw).to_owned();
    if text.is_empty() {
        return Ok(None);
    }
    let negative = text.starts_with('(') && text.ends_with(')');
    if negative {
        text = kassiber_pytext::strip(&text[1..text.len() - 1]).to_owned();
    }
    for symbol in [
        "$", "€", "£", "CHF", "USD", "EUR", "GBP", "BTC", "XBT", "LBTC", "SATS", "SAT",
    ] {
        text = text.replace(symbol, "");
    }
    text = kassiber_pytext::strip(&text.replace(['\u{a0}', ' '], "")).to_owned();
    if text.is_empty() {
        return Ok(None);
    }
    if text.contains('.') && text.contains(',') {
        text = if text.rfind('.') > text.rfind(',') {
            text.replace(',', "")
        } else {
            text.replace('.', "").replace(',', ".")
        };
    } else if text.contains(',') {
        text = if text.matches(',').count() > 1 {
            text.replace(',', "")
        } else {
            text.replace(',', ".")
        };
    } else if text.matches('.').count() > 1 {
        text = text.replace('.', "");
    }
    if negative && !text.starts_with('-') {
        text.insert(0, '-');
    }
    // A non-finite quantity or cash cell is no number either (f3a0289be).
    match text.parse() {
        Ok(Number::Finite(n)) => Ok(Some(Number::Finite(n))),
        _ => Err(()),
    }
    .map_err(|_| {
        AppError::new(
            "validation",
            format!(
                "{label}: {field} is not a number ({})",
                kassiber_pytext::repr_str(raw)
            ),
        )
    })
}
fn currency(raw: &str) -> String {
    let text = kassiber_pytext::strip(raw);
    if ["l-btc", "lbtc"].contains(&text.to_lowercase().as_str()) {
        "LBTC".into()
    } else if text.len() == 64 && text.bytes().all(|c| c.is_ascii_hexdigit()) {
        text.to_ascii_lowercase()
    } else {
        kassiber_pytext::upper(text)
    }
}
fn bitcoin(raw: &str) -> Option<&'static str> {
    match raw {
        "BTC" | "XBT" => Some("bitcoin:btc"),
        "LBTC" => Some("liquid:lbtc"),
        _ => None,
    }
}
fn fiat(raw: &str) -> bool {
    artifact_csv::list(value(metadata(), "fiat")).contains(&s(raw))
}
fn date(raw: &str, label: &str) -> Result<i64> {
    let raw = kassiber_pytext::strip(raw);
    if raw.is_empty() {
        return Err(AppError::new(
            "validation",
            format!("{label}: missing Date"),
        ));
    }
    let mut candidate = raw.to_owned();
    let mut parts = raw.splitn(3, '.');
    if let (Some(day), Some(month), Some(rest)) = (parts.next(), parts.next(), parts.next()) {
        let (year, tail) = rest.split_once([' ', 'T']).unwrap_or((rest, ""));
        if (1..=2).contains(&day.chars().count())
            && (1..=2).contains(&month.chars().count())
            && year.chars().count() == 4
            && [day, month, year].iter().all(|v| {
                v.chars()
                    .all(|c| kassiber_pytext::decimal_value(c as u32).is_some())
            })
        {
            let integer = |raw: &str| {
                kassiber_pytext::parse_int(raw)
                    .ok()
                    .and_then(|n| u32::try_from(n).ok())
            };
            if let (Some(day), Some(month)) = (integer(day), integer(month)) {
                candidate = format!(
                    "{year}-{month:02}-{day:02}{}",
                    if tail.is_empty() {
                        String::new()
                    } else {
                        format!("T{}", kassiber_pytext::strip(tail))
                    }
                );
            }
        }
    }
    utc(&candidate)?.ok_or_else(|| {
        AppError::new(
            "validation",
            format!("{label}: Date '{raw}' is not a recognized date"),
        )
    })
}
/// The file's own value of what the row received or sent, for a leg without a
/// payment in the book currency. `_decimal_cell`: junk is no value; a
/// non-finite value is the error that marks only this row reviewable instead
/// of refusing the whole comparison.
fn stated_value(record: &[(String, String)], inbound: bool) -> (Option<Number>, String) {
    let raw = presentation_cell(
        record,
        if inbound {
            &[
                "Buy Value in Account Currency",
                "Buy Value in EUR",
                "Buy Value",
            ]
        } else {
            &[
                "Sell Value in Account Currency",
                "Sell Value in EUR",
                "Sell Value",
            ]
        },
    );
    let mut cleaned = raw.replace(['\u{a0}', ' '], "");
    cleaned = if cleaned.contains(',') && cleaned.rfind(',') > cleaned.rfind('.') {
        cleaned.replace('.', "").replace(',', ".")
    } else {
        cleaned.replace(',', "")
    };
    match cleaned.parse::<Number>() {
        Ok(Number::Finite(n)) => (Number::Finite(n).abs().ok(), String::new()),
        Ok(_) => (None, "Comparison values must be finite".into()),
        Err(_) => (None, String::new()),
    }
}
fn normalize(
    record: &[(String, String)],
    index: usize,
    tool: &str,
    label: &str,
    book_currency: &str,
) -> Result<Option<Tool>> {
    let ct = tool == "cointracking";
    let c = |names: &[&str]| cell(record, names);
    let incoming = currency(&c(if ct {
        &["Buy Currency"]
    } else {
        &["Incoming Asset"]
    }));
    let outgoing = currency(&c(if ct {
        &["Sell Currency"]
    } else {
        &["Outgoing Asset"]
    }));
    let mut fee_asset = currency(&c(if ct {
        &["Fee Currency", "Fee Cur."]
    } else {
        &["Fee Asset", "Fee Asset (optional)"]
    }));
    let mut in_asset = bitcoin(&incoming);
    let mut out_asset = bitcoin(&outgoing);
    if in_asset.is_some() && out_asset.is_some() {
        return Err(AppError::new(
            "validation",
            format!("{label} row {index} has Bitcoin on both sides"),
        ));
    }
    let fee_raw = c(if ct {
        &["Fee", "Fee Amount"]
    } else {
        &["Fee Amount", "Fee Amount (optional)"]
    });
    let mut fee = number(&fee_raw, "Fee Amount", &format!("{label} row {index}"))?;
    let standalone = in_asset.is_none() && out_asset.is_none() && bitcoin(&fee_asset).is_some();
    if standalone {
        out_asset = bitcoin(&fee_asset);
        fee_asset.clear();
        fee = None;
    }
    if in_asset.is_none() && out_asset.is_none() {
        return Ok(None);
    }
    let inbound = in_asset.is_some();
    let opposing = if inbound { &outgoing } else { &incoming };
    if !opposing.is_empty() && !fiat(opposing) {
        return Err(AppError::new(
            "validation",
            format!("{label} row {index} trades Bitcoin against unsupported asset {opposing}"),
        ));
    }
    let direction = if inbound { "inbound" } else { "outbound" };
    let raw_type = c(if ct { &["Type"] } else { &["Label"] });
    let key = folded(&raw_type);
    let mapped = if standalone {
        "Spend".into()
    } else if key.is_empty() {
        return Err(AppError::new(
            "validation",
            format!("{label} row is missing its transaction type"),
        ));
    } else if key == "trade" {
        if inbound { "Buy" } else { "Sell" }.into()
    } else if key == "transfer" {
        if inbound { "Deposit" } else { "Withdrawal" }.into()
    } else {
        let v = value(value(metadata(), &format!("{tool}_types")), &key);
        if matches!(v, Value::Null) {
            return Err(AppError::new(
                "validation",
                format!(
                    "{label} transaction type '{}' needs review before import",
                    kassiber_pytext::strip(&raw_type)
                ),
            ));
        }
        py_str(v)
    };
    // Unsupported third-asset fees are refused before generic leg parsing.
    let fee_supported =
        bitcoin(&fee_asset).is_some() || (fiat(&fee_asset) && &fee_asset == opposing);
    if !fee_supported
        && fee
            .as_ref()
            .map(|v| v.abs()?.greater(&Number::zero()))
            .transpose()?
            .unwrap_or(false)
    {
        let display = if fee_asset.is_empty() {
            "None"
        } else {
            &fee_asset
        };
        return Err(AppError::new(
            "validation",
            format!("{label} row {index} has a fee in unsupported asset {display}"),
        ));
    }
    let row_label = format!("Ledger row {index}");
    let received = number(
        &if !standalone && (inbound || fiat(opposing)) {
            c(if ct {
                &["Buy Amount"]
            } else {
                &["Incoming Amount"]
            })
        } else {
            String::new()
        },
        "Received Amount",
        &row_label,
    )?;
    let sent = number(
        &if !standalone && (!inbound || fiat(opposing)) {
            c(if ct {
                &["Sell Amount"]
            } else {
                &["Outgoing Amount"]
            })
        } else {
            String::new()
        },
        "Sent Amount",
        &row_label,
    )?;
    let amount = if standalone {
        number(&fee_raw, "Sent Amount", &row_label)?
    } else if inbound {
        received.clone()
    } else {
        sent.clone()
    };
    let Some(amount) = amount else {
        return Err(AppError::new("validation",format!("{row_label}: no Bitcoin leg found (expected BTC, LBTC, or SATS on the Received or Sent side)")));
    };
    let generic = value(value(metadata(), "generic_types"), &mapped.to_lowercase());
    let generic = artifact_csv::list(generic);
    if generic[0] != s(direction) {
        return Err(AppError::new(
            "validation",
            format!(
                "{row_label}: Type '{mapped}' is {} but the Bitcoin leg is {direction}",
                py_str(&generic[0])
            ),
        ));
    }
    let mut kind = if matches!(generic[1], Value::Null) {
        None
    } else {
        Some(py_str(&generic[1]))
    };
    if (ct && key == "expense (non taxable)")
        || (!ct && ["non-taxable (out)", "steuerfrei (aus)"].contains(&key.as_str()))
    {
        kind = Some("expense_non_taxable".into());
    }
    let cash = if fiat(opposing) {
        if inbound {
            sent
        } else {
            received
        }
    } else {
        None
    };
    let mut fee_btc = Number::zero();
    let mut fee_cash = Number::zero();
    if fee_supported {
        if let Some(fee) = fee {
            if fee.abs()?.greater(&Number::zero())? {
                if bitcoin(&fee_asset).is_some() {
                    fee_btc = abs(fee)?;
                } else if cash.is_none() {
                    return Err(AppError::new(
                        "validation",
                        format!("{row_label}: a fiat fee ({fee_asset}) needs a matching cash leg"),
                    ));
                } else {
                    fee_cash = abs(fee)?;
                }
            }
        }
    }
    let mut cash = cash
        .map(abs)
        .transpose()?
        .map(|n| {
            // CoinTracking states what was paid or paid out, fee included;
            // Blockpit states the cash leg without its fee.
            if ct {
                if inbound && fee_cash.greater(&n)? {
                    return Err(AppError::new(
                        "validation",
                        format!("{row_label}: the fee is larger than the amount that includes it"),
                    ));
                }
                Ok(n)
            } else if inbound {
                n.add(&fee_cash)
            } else {
                let delta = n.sub(&fee_cash)?;
                Ok(if delta.greater(&Number::zero())? {
                    delta
                } else {
                    Number::zero()
                })
            }
        })
        .transpose()?;
    // The importer calculates a rate even though this report consumes only value.
    if cash.is_some() && !amount.is_zero() {
        amount.greater(&Number::zero())?;
    }
    if !["", book_currency].contains(&opposing.as_str()) {
        cash = None;
    }
    let (cash, value_error) = match cash {
        Some(_) => (cash, String::new()),
        None => stated_value(record, inbound),
    };
    in_asset = in_asset.or(out_asset);
    // CoinTracking's send is the wallet debit; the comparison keeps the
    // principal and the fee apart, as for the book's own rows.
    let mut amount = abs(amount)?;
    if ct && !inbound && fee_btc.greater(&Number::zero())? {
        if fee_btc.greater(&amount)? {
            return Err(AppError::new(
                "validation",
                format!("{row_label}: the fee is larger than the amount that includes it"),
            ));
        }
        amount = amount.sub(&fee_btc)?;
    }
    Ok(Some(Tool {
        index,
        source: String::new(),
        label: String::new(),
        txid: kassiber_pytext::strip(&c(if ct {
            &["Tx-ID (optional)", "Tx-ID", "Trade ID"]
        } else {
            &["Trx. ID", "Trx. ID (optional)", "Transaction ID"]
        }))
        .into(),
        at: Some(date(
            &c(if ct {
                &["Date"]
            } else {
                &["Date (UTC)", "Date"]
            }),
            &row_label,
        )?),
        direction: direction.into(),
        asset: in_asset.unwrap().into(),
        amount: amount.msat()?,
        fee: fee_btc.msat()?,
        kind,
        cash,
        uncompared_currency: None,
        error: value_error,
    }))
}
fn platform(tool: &str) -> Result<Format> {
    match tool {
        "cointracking" => Ok(Format::CoinTracking),
        "blockpit" => Ok(Format::Blockpit),
        _ => Err(AppError::new("validation", "Unknown tax platform")),
    }
}
fn crypto_legs(
    record: &[(String, String)],
    index: usize,
    tool: &str,
    book_currency: &str,
    booked: &std::collections::BTreeSet<usize>,
) -> Result<Vec<Tool>> {
    platform_comparison_legs(platform(tool)?, index, record, booked)?
        .into_iter()
        .map(|leg| {
            let inbound = leg.direction == "inbound";
            let held = asset(&leg.asset).0;
            // The value columns are about the coin named beside them, never
            // about a fee charged in a third asset.
            let named = currency(&presentation_cell(
                record,
                &[if inbound {
                    "Buy Currency"
                } else {
                    "Sell Currency"
                }],
            ));
            let valued = bitcoin(&named).map_or_else(|| asset(&named).0 == held, |id| id == held);
            let paid = leg
                .fiat_value
                .filter(|_| leg.fiat_currency.as_deref() == Some(book_currency))
                .map(Number::Finite);
            let (cash, error) = match paid {
                None if valued => stated_value(record, inbound),
                paid => (paid, String::new()),
            };
            Ok(Tool {
                index,
                source: String::new(),
                label: String::new(),
                txid: leg.provider_id.unwrap_or_default(),
                at: utc(&leg.occurred_at)?,
                direction: leg.direction,
                asset: held,
                amount: leg.amount.into(),
                fee: leg.fee.into(),
                kind: leg.kind,
                uncompared_currency: leg.fiat_currency.filter(|_| cash.is_none()),
                cash,
                error,
            })
        })
        .collect()
}

pub(super) fn tool_rows(
    bytes: &[u8],
    tool: &str,
    label: &str,
    book_currency: &str,
    include_other_assets: bool,
) -> Result<(Vec<Tool>, usize)> {
    let bytes = bytes.strip_prefix(&[0xef, 0xbb, 0xbf]).unwrap_or(bytes);
    let text = std::str::from_utf8(bytes).map_err(|e| {
        let at = e.valid_up_to();
        let len = e.error_len().unwrap_or(bytes.len() - at);
        let location = if len == 1 {
            format!("byte 0x{:02x} in position {at}", bytes[at])
        } else {
            format!("bytes in position {at}-{}", at + len - 1)
        };
        let reason = if e.error_len().is_none() {
            "unexpected end of data"
        } else if !(0xc2..=0xf4).contains(&bytes[at]) {
            "invalid start byte"
        } else {
            "invalid continuation byte"
        };
        AppError::new(
            "internal_error",
            format!("'utf-8' codec can't decode {location}: {reason}"),
        )
    })?;
    let mut records = super::cross_check_dialect::read(text)?
        .into_iter()
        .filter(|r| r.iter().any(|s| !kassiber_pytext::strip(s).is_empty()));
    let header = records
        .next()
        .unwrap_or_default()
        .into_iter()
        .map(|s| kassiber_pytext::strip(&s).to_owned())
        .collect::<Vec<_>>();
    let missing = artifact_csv::list(value(metadata(), &format!("{tool}_required")))
        .iter()
        .filter(|v| !header.iter().any(|h| folded(h) == folded(&py_str(v))))
        .map(py_str)
        .collect::<Vec<_>>();
    if !missing.is_empty() {
        return Err(AppError::new(
            "validation",
            format!(
                "{label} CSV is missing required columns: {}",
                missing.join(", ")
            ),
        )
        .with_hint(format!(
            "Export the full transaction history from {label}, not a summary or tax-form CSV."
        )));
    }
    let mut result = Vec::new();
    let mut other = 0;
    let mut table: Vec<Vec<(String, String)>> = Vec::new();
    for raw in records {
        let mut record: Vec<(String, String)> = Vec::new();
        for (i, h) in header.iter().enumerate().filter(|(_, h)| !h.is_empty()) {
            let v = raw.get(i).cloned().unwrap_or_default();
            if let Some((_, slot)) = record.iter_mut().find(|(k, _)| k == h) {
                *slot = v;
            } else {
                record.push((h.clone(), v));
            }
        }
        table.push(record);
    }
    let booked = if include_other_assets {
        platform_booked_fees(platform(tool)?, &table)
    } else {
        Default::default()
    };
    for (position, record) in table.into_iter().enumerate() {
        let index = position + 1;
        let parsed = if include_other_assets {
            crypto_legs(&record, index, tool, book_currency, &booked)
        } else {
            normalize(&record, index, tool, label, book_currency)
                .map(|row| row.into_iter().collect())
        };
        let rows = match parsed {
            Ok(rows) if rows.is_empty() => {
                other += 1;
                continue;
            }
            Ok(rows) => rows,
            Err(e) if e.code == "internal_error" => return Err(e),
            Err(e) => vec![Tool {
                index,
                source: String::new(),
                label: String::new(),
                txid: presentation_cell(
                    &record,
                    &["Tx-ID", "Tx-ID (optional)", "Trx. ID", "Trx. ID (optional)"],
                ),
                at: utc(&presentation_cell(&record, &["Date", "Date (UTC)"]))?,
                direction: String::new(),
                asset: String::new(),
                amount: 0.into(),
                fee: 0.into(),
                kind: None,
                cash: None,
                uncompared_currency: None,
                error: e.message,
            }],
        };
        let source = presentation_cell(
            &record,
            if tool == "cointracking" {
                &["Exchange"]
            } else {
                &["Integration Name"]
            },
        );
        let label = presentation_cell(
            &record,
            if tool == "cointracking" {
                &["Type"]
            } else {
                &["Label"]
            },
        );
        for mut row in rows {
            row.source = if source.is_empty() {
                "—".into()
            } else {
                source.clone()
            };
            row.label = label.clone();
            result.push(row);
        }
    }
    if tool == "cointracking" && !include_other_assets {
        // An `Other Fee` row and another asset's trade naming the same Bitcoin
        // fee are one fee, as for the importer.
        let is = |row: &Tool, names: &[&str]| names.contains(&folded(&row.label).as_str());
        let key = |row: &Tool| {
            (
                row.source.clone(),
                row.at,
                row.asset.clone(),
                row.amount.clone(),
            )
        };
        let mut fees = std::collections::BTreeMap::<_, usize>::new();
        for row in result
            .iter()
            .filter(|row| is(row, &["other fee"]) && row.error.is_empty())
        {
            *fees.entry(key(row)).or_default() += 1;
        }
        result.retain(|row| {
            // Only a fee standing in for its row is a spend under a type that
            // is not one.
            let standalone = row.kind.as_deref() == Some("spend")
                && !is(row, &["spend", "other fee", "other expense"]);
            match fees.get_mut(&key(row)) {
                Some(left) if standalone && *left > 0 => {
                    *left -= 1;
                    other += 1;
                    false
                }
                _ => true,
            }
        });
    }
    Ok((result, other))
}

#[cfg(test)]
mod tests {
    use super::*;

    const HEAD: &str =
        "Type,Buy Amount,Buy Currency,Sell Amount,Sell Currency,Fee,Fee Currency,Exchange,Date\n";

    fn read(rows: &str) -> (Vec<Tool>, usize) {
        let file = format!("{HEAD}{rows}");
        tool_rows(
            file.as_bytes(),
            "cointracking",
            "CoinTracking",
            "EUR",
            false,
        )
        .unwrap()
    }

    /// Every asset's legs follow the same fee convention as the import.
    #[test]
    fn other_assets_book_one_fee_once_and_split_an_inclusive_send() {
        let trade = "Trade,300,EUR,1,ETH,0.5,BNB,X,2025-02-01\n";
        let other = "Other Fee,,,0.5,BNB,,,X,2025-02-01\n";
        let read = |rows: &str| {
            let file = format!("{HEAD}{rows}");
            tool_rows(file.as_bytes(), "cointracking", "CoinTracking", "EUR", true)
                .unwrap()
                .0
        };
        for (rows, count) in [
            (trade.to_owned(), 1),
            (format!("{trade}{other}"), 1),
            (format!("{other}{trade}"), 1),
            (format!("{trade}{trade}{other}"), 2),
        ] {
            let legs = read(&rows);
            let fees = legs.iter().filter(|r| r.asset == asset("BNB").0).count();
            assert_eq!(fees, count, "{rows}");
        }
        let send = &read("Withdrawal,,,2,ETH,0.5,ETH,X,2025-02-01\n")[0];
        assert_eq!(send.amount, 150_000_000_000_i64.into());
        assert_eq!(send.fee, 50_000_000_000_i64.into());
    }

    /// The comparison reads a CoinTracking fee as the importer does.
    #[test]
    fn cointracking_fees_read_as_the_importer_reads_them() {
        let trade = "Trade,300,EUR,1,ETH,0.0001,BTC,X,2025-02-01\n";
        let other = "Other Fee,,,0.0001,BTC,,,X,2025-02-01\n";
        // One fee, whichever row comes first; two trades keep the second's.
        for (rows, kept, skipped) in [
            (format!("{trade}{other}"), 1, 1),
            (format!("{other}{trade}"), 1, 1),
            (format!("{trade}{trade}{other}"), 2, 1),
            (format!("{trade}{}", other.replace(",X,", ",Y,")), 2, 0),
            (trade.to_owned(), 1, 0),
        ] {
            let (found, others) = read(&rows);
            assert_eq!((found.len(), others), (kept, skipped), "{rows}");
        }
        for row in [
            "Trade,1,BTC,10,EUR,12,EUR,X,2025-02-01\n",
            "Withdrawal,,,0.001,BTC,0.002,BTC,X,2025-02-01\n",
        ] {
            let (found, _) = read(row);
            assert!(found[0].error.contains("the fee is larger"), "{row}");
        }
        assert!(read("Trade,1,BTC,10,EUR,2,EUR,X,2025-02-01\n").0[0]
            .error
            .is_empty());
    }
}
