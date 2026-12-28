use super::assets::{Scope, Tally};
use super::exchange::Columns;
use super::river::{abs, number, positive, repr, truth, zero};
use super::*;

pub(in crate::file_import) const CSV_LAYOUTS: crate::file_import::signatures::Layouts = &[&[
    "operation date",
    "currency ticker",
    "operation type",
    "operation amount",
    "operation hash",
]];

const REQUIRED: &[&str] = &[
    "Operation Date",
    "Currency Ticker",
    "Operation Type",
    "Operation Amount",
    "Operation Hash",
];

/// Ledger aggregates each operation per account. Keep the public chain
/// reference intact and disambiguate equal legs only inside this wallet.
pub(super) type Leg = (String, String, String, i64, i64);

pub(super) fn leg(fields: &Fields) -> Leg {
    (
        string(fields, "external_id"),
        string(fields, "direction"),
        string(fields, "asset"),
        integer_or_zero(fields.get("amount")),
        integer_or_zero(fields.get("fee")),
    )
}

pub(super) fn align_accounts(
    conn: &Connection,
    wallet: &str,
    records: &[Record],
    matched: &mut [Option<Option<String>>],
    positions: &mut BTreeMap<usize, String>,
) -> Result<(), AppError> {
    let mut groups = BTreeMap::<Leg, BTreeMap<String, Vec<usize>>>::new();
    for (i, r) in records.iter().enumerate() {
        if !repeat::precise(r)
            || synthetic_csv_identity(
                &string(&r.fields, "external_id"),
                &string(&r.fields, "raw_json"),
            )
            .is_some()
        {
            continue;
        }
        groups
            .entry(leg(&r.fields))
            .or_default()
            .entry(repeat::account(Format::LedgerLive, &r.fields))
            .or_default()
            .push(i);
    }
    for (key, accounts) in groups {
        // The preliminary lookup already found any stored leg with these
        // economics. Avoid a second read for new operations.
        let mut prior = BTreeMap::new();
        if accounts.values().flatten().any(|&i| matched[i].is_some()) {
            for row in query_fields(conn,
                "SELECT id, fingerprint, raw_json FROM transactions WHERE wallet_id=? AND external_id=? AND direction=? AND asset=? AND amount=? AND fee=?",
                params![wallet, key.0, key.1, key.2, key.3, key.4])? {
                let name = repeat::account(Format::LedgerLive, &row);
                if prior.insert(name, (string(&row,"id"), string(&row,"fingerprint"))).is_some() {
                    return Err(repeat::conflicting_export());
                }
            }
        }
        if accounts.len() == 1 && prior.len() <= 1 {
            // A lone debit still supports a renamed account. A credit to a
            // different named account needs both receipts to rule out a rename.
            if key.1 == "inbound"
                && !prior.is_empty()
                && !prior.contains_key("")
                && !accounts.contains_key("")
                && !accounts.keys().any(|name| prior.contains_key(name))
            {
                return Err(repeat::conflicting_export());
            }
            if prior.is_empty() || !accounts.keys().any(|name| prior.contains_key(name)) {
                continue;
            }
        } else if accounts.contains_key("")
            || prior.contains_key("")
            || (!prior.is_empty() && !accounts.keys().any(|name| prior.contains_key(name)))
        {
            return Err(repeat::conflicting_export());
        }
        for (name, indices) in accounts {
            let existing = prior.get(&name);
            let fp = existing.map(|(_, fp)| fp.clone()).unwrap_or_else(|| {
                let identity = json!(["ledger-account-v1", wallet, key, name]);
                Sha256::digest(identity.to_string().as_bytes())
                    .iter()
                    .map(|b| format!("{b:02x}"))
                    .collect()
            });
            for i in indices {
                matched[i] = existing.map(|(id, _)| Some(id.clone()));
                positions.insert(i, fp.clone());
            }
        }
    }
    Ok(())
}

/// The rows a wallet import keeps. Without a `scope` (no target wallet),
/// the reference's reading: BTC/LBTC rows only, others left out uncounted.
/// With one, another crypto asset's row is kept in the `crypto` scope as a
/// deposit or withdrawal of that asset, or counted (`assets::file_row`).
pub(super) fn parse(
    rows: Vec<csv::Row>,
    scope: Option<Scope>,
    tally: &mut Tally,
) -> Result<Vec<csv::Row>, AppError> {
    exchange::headers(&rows, REQUIRED, "Ledger Live")?;
    rows.into_iter()
        .enumerate()
        .filter_map(|(index, row)| record(row, index + 1, scope, tally).transpose())
        .collect::<Result<_, _>>()
        .map(synthetic::number_occurrences)
}

pub(super) fn record(
    mut row: csv::Row,
    index: usize,
    scope: Option<Scope>,
    tally: &mut Tally,
) -> Result<Option<csv::Row>, AppError> {
    for (key, value) in row.data.as_object_mut().unwrap() {
        if ["account xpub", "account xpub fingerprint", "xpub"]
            .contains(&river::column(key).as_str())
        {
            *value = json!("[redacted]");
        }
    }
    let c = Columns::new(&row);
    let ticker = c.opt(&["Currency Ticker"]).map(|v| super::asset(&v));
    let name = format!("Ledger Live row {index}");
    let asset = match scope {
        None => exchange::bitcoin(ticker.as_deref()).map(str::to_owned),
        Some(scope) => assets::file_row(ticker.as_deref(), scope, tally, &name)?,
    };
    let Some(asset) = asset else {
        return Ok(None);
    };
    let bitcoin = exchange::bitcoin(Some(&asset)).is_some();
    let operation = c.get(&["Operation Type"]);
    let tag = kassiber_pytext::casefold(kassiber_pytext::strip(
        operation.as_deref().unwrap_or_default(),
    ));
    let (direction, kind) = match tag.as_str() {
        "in" | "receive" | "received" => ("inbound", "deposit"),
        "out" | "send" | "sent" => ("outbound", "withdrawal"),
        _ => {
            let operation = operation.as_deref().unwrap_or("None");
            return Err(AppError::new(
                "validation",
                match scope {
                    Some(_) => format!("{name} has unsupported operation type '{operation}'"),
                    None => format!("Ledger Live CSV has unsupported operation type '{operation}'"),
                },
            )
            .with_hint(
                "Ledger Live imports support IN/OUT wallet movement rows for BTC/LBTC only.",
            ));
        }
    };
    let amount = number(c.get(&["Operation Amount"]))?;
    if amount
        .as_ref()
        .is_some_and(|n| matches!(n, PriceNumber::Special(v) if v.contains("sNaN")))
    {
        return Err(decimal_error(DecimalError::InvalidOperation));
    }
    if amount.as_ref().is_none_or(|n| !truth(n)) {
        let fee = abs(number(c.get(&["Operation Fees"]))?
            .filter(truth)
            .unwrap_or_else(zero))?;
        if positive(&fee)? {
            // A Bitcoin fee-only row is the reference's skip. Another
            // asset's (a token send's gas, a failed transaction, a contract
            // call) moves value the export does not attribute: refused.
            if bitcoin {
                return Ok(None);
            }
            return Err(AppError::new(
                "validation",
                format!("{name} has no {asset} amount but a fee of {}", repr(&fee)),
            )
            .with_hint("Ledger Live's export does not say which asset pays this fee or what the operation moved, so Kassiber does not guess it. Record it yourself with the generic CSV/JSON import."));
        }
        return Err(AppError::new(
            "validation",
            match scope {
                Some(_) => format!("{name} has no {asset} amount"),
                None => "Ledger Live CSV has a BTC row with an empty amount".into(),
            },
        ));
    }
    let fee = assets::stored_abs(
        &asset,
        number(c.get(&["Operation Fees"]))?
            .filter(truth)
            .unwrap_or_else(zero),
    )?;
    let occurred = c.get(&["Operation Date"]);
    let amount = assets::stored_abs(&asset, amount.unwrap())?;
    // A token transfer's fee may be paid in the chain's coin, and the export
    // does not say which: an outgoing row of another asset with a fee is
    // refused rather than charge that fee in the wrong asset.
    if !bitcoin && direction == "outbound" && positive(&fee)? {
        return Err(AppError::new(
            "validation",
            format!("{name} sends {asset} with a fee of {}", repr(&fee)),
        )
        .with_hint("Ledger Live's export does not say which asset pays a send's fee (a token's fee is paid in its chain's coin), so Kassiber does not guess it. Record this send yourself with the generic CSV/JSON import."));
    }
    // Ledger Live's Bitcoin `OUT` amount is the wallet debit: its owned
    // inputs less change, so the miner fee is already in it, and `Operation
    // Fees` repeats that fee. The row keeps both, marked fee-inclusive, so the
    // send's principal is the amount less the fee.
    // Compared as stored (msat); a value that cannot be stored is left to
    // the row's own refusal.
    let stored = |n: &PriceNumber| match n {
        PriceNumber::Finite(v) => super::msat(v).ok(),
        PriceNumber::Special(_) => None,
    };
    let includes_fee = bitcoin && direction == "outbound" && stored(&fee).is_some_and(|f| f > 0);
    if includes_fee && stored(&amount).is_some_and(|a| Some(a) < stored(&fee)) {
        return Err(AppError::new(
            "validation",
            format!("{name} sends {} {asset} with a larger fee of {}", repr(&amount), repr(&fee)),
        )
        .with_hint("Ledger Live's send amount already includes its fee, so the fee cannot be larger. Check the export; record this send yourself with the generic CSV/JSON import if it is right."));
    }
    let hash = c.opt(&["Operation Hash"]);
    let synthetic_id = hash.is_none();
    let txid = match hash {
        Some(hash) => hash,
        None => {
            use synthetic::Part::{Number, Text};
            synthetic::economic_id(
                "ledgerlive",
                &[
                    Text(occurred.as_deref()),
                    Text(Some(direction)),
                    Text(Some(&asset)),
                    Number(&amount),
                    Number(&fee),
                ],
            )?
        }
    };
    let account = c.opt(&["Account Name"]);
    let description = account.map_or_else(
        || format!("Ledger Live {kind}"),
        |name| format!("Ledger Live {kind} - {name}"),
    );
    Ok(Some(csv::Row {
        data: json!({
            "txid": txid,
            "occurred_at": occurred,
            "direction": direction,
            "asset": asset,
            "amount": repr(&amount),
            "fee": repr(&if direction == "outbound" { fee } else { zero() }),
            "amount_includes_fee": if includes_fee { "true" } else { "" },
            super::FEE_INCLUSIVE_REPAIR: includes_fee,
            "kind": kind,
            "description": description,
            "counterparty": "Ledger Live",
            "raw_json": config::stored_json(&c.json()),
            synthetic::MARKER: synthetic_id,
        }),
        headers: vec![],
        rest: None,
        original: None,
    }))
}
