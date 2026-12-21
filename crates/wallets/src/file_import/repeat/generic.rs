//! Resolve generic payments and legacy positional fingerprints against prior imports.
use super::*;

/// A payment hash can outlive a provider's timestamp correction. Look only
/// at ID-less payments from an actual generic import into this wallet.
/// A transfer's other leg and a different wallet remain independent.
pub(super) fn previous_payment(
    conn: &Connection,
    wallet: &str,
    fields: &Fields,
) -> Result<Option<Fields>, AppError> {
    let rows = query_fields(
        conn,
        "SELECT t.* FROM transactions t
         WHERE t.payment_hash=? AND t.wallet_id=? AND t.direction=? AND t.asset=?
           AND COALESCE(t.external_id,'')='' AND EXISTS (
             SELECT 1 FROM import_batch_transactions bt JOIN import_batches b ON b.id=bt.batch_id
             WHERE bt.transaction_id=t.id AND b.wallet_id=t.wallet_id AND b.profile_id=t.profile_id
               AND b.source_format IN ('csv','json'))
         ORDER BY (t.occurred_at=? AND t.amount=? AND t.fee=?) DESC LIMIT 2",
        params![
            fields["payment_hash"],
            wallet,
            fields["direction"],
            fields["asset"],
            fields["occurred_at"],
            fields["amount"],
            fields["fee"]
        ],
    )?;
    if rows.len() < 2 {
        return Ok(rows.into_iter().next());
    }
    // An explicitly accepted second payment can already exist. Only
    // an exact, unique repeat is safe to resolve in such a book.
    let mut exact = rows.into_iter().filter(|row| {
        payment_key(row) == payment_key(fields)
            && row.get("occurred_at") == fields.get("occurred_at")
    });
    let row = exact.next().ok_or_else(conflicting_export)?;
    if exact.next().is_some() {
        return Err(conflicting_export());
    }
    Ok(Some(row))
}

/// A newly displaced payment may have arrived in a one-row statement
/// even though its old position is held by another payment. Bind its slot
/// to the distinct payment hash so removing the older import cannot hide it.
fn payment_position(wallet: &str, fields: &Fields) -> Option<String> {
    let payment = string(fields, "payment_hash");
    (!payment.is_empty()).then(|| {
        fingerprint_parts(
            wallet,
            &format!("payment:{payment}"),
            &string(fields, "occurred_at"),
            &string(fields, "direction"),
            &string(fields, "asset"),
            &msat_to_btc(integer_or_zero(fields.get("amount"))),
            &msat_to_btc(integer_or_zero(fields.get("fee"))),
        )
    })
}

/// An id-less row can occupy the position of a different payment when an
/// export is reordered or starts later. Give a genuinely new occurrence the
/// next free legacy fingerprint. Reserve all other incoming positions, too.
pub(super) fn free_position(
    conn: &Connection,
    wallet: &str,
    record: &Record,
    next: &mut BTreeMap<String, usize>,
    reserved: &mut BTreeSet<String>,
) -> Result<String, AppError> {
    let identity = |id: &str| {
        fingerprint_parts(
            wallet,
            id,
            &string(&record.fields, "occurred_at"),
            &string(&record.fields, "direction"),
            &string(&record.fields, "asset"),
            &record.amount.to_string(),
            &record.fee.to_string(),
        )
    };
    let mut exists = conn
        .prepare_cached("SELECT EXISTS(SELECT 1 FROM transactions WHERE fingerprint=?)")
        .map_err(database_error)?;
    let mut free = |key: &str| -> Result<bool, AppError> {
        Ok(reserved.insert(key.to_owned())
            && !exists
                .query_row([key], |r| r.get::<_, bool>(0))
                .map_err(database_error)?)
    };
    if let Some(key) = payment_position(wallet, &record.fields) {
        if free(&key)? {
            return Ok(key);
        }
    }
    let ordinal = next.entry(identity("")).or_default();
    loop {
        *ordinal += 1;
        let key = identity(&occurrence(*ordinal));
        if free(&key)? {
            return Ok(key);
        }
    }
}

fn occurrence(n: usize) -> String {
    if n == 1 {
        String::new()
    } else {
        format!("occurrence:{n}")
    }
}

/// Generic CSV/JSON can replace the source cells with arbitrary raw_json.
/// Old books rounded BTC quantities. In the absence of the cells, the stored
/// fingerprint is the remaining proof of exactly which decimals were read.
fn exact_spellings(units: i64) -> Vec<String> {
    let base = msat_to_btc(units);
    let mut fixed = dec(&base)
        .expect("msat")
        .to_fixed_string()
        .expect("fixed msat");
    let scale = fixed
        .split_once('.')
        .map_or(0, |(_, fraction)| fraction.len());
    let mut variants = vec![base];
    if scale == 0 {
        fixed.push('.');
    }
    // Decimal preserves trailing zeros through the import context's
    // precision. A 1-msat value can also have ten leading fractional zeros.
    for _ in scale..(CTX.prec as usize + 10) {
        fixed.push('0');
        variants.push(dec(&fixed).expect("decimal padding").to_string());
    }
    variants
}

// Source cells are hints about the original spelling, never a proof by
// themselves: generic raw_json may have been supplied separately.
fn source_quantities(row: &Fields) -> Option<(String, String, bool)> {
    let raw: Json = serde_json::from_str(&string(row, "raw_json")).ok()?;
    let asset = string(row, "asset");
    let quantity = |key: &str| {
        let units = integer_or_zero(row.get(key));
        let text = match raw.get(key) {
            Some(Json::Number(n)) => n.to_string(),
            Some(Json::String(s)) if !s.trim().is_empty() => s.clone(),
            _ if key == "fee" && units == 0 => "0".into(),
            _ => return None,
        };
        let value = dec(&text).ok()?.abs(&CTX).ok()?;
        let exact = assets::exact_units(&asset, key, &value).ok() == Some(units);
        Some((value.to_string(), exact))
    };
    let (a, exact_a) = quantity("amount")?;
    let (f, exact_f) = quantity("fee")?;
    Some((a, f, exact_a && exact_f))
}

/// With the same explicit ID and movement, an unrelated new column is
/// immaterial to the fingerprint. Verify the old decimal spellings against
/// that fingerprint before keeping it. The normal merge still checks for
/// new confirmations, prices and evidence independently.
pub(super) fn referenced_quantities(row: &Fields, old: &str) -> bool {
    let Some((amount, fee, true)) = source_quantities(row) else {
        return false;
    };
    fingerprint_parts(
        &string(row, "wallet_id"),
        &string(row, "external_id"),
        &string(row, "occurred_at"),
        &string(row, "direction"),
        &string(row, "asset"),
        &amount,
        &fee,
    ) == old
}

/// Try source hints first, then the possible decimal scales. A zero fee
/// is usually written without padding, even for an 18-place amount.
/// Limit the extra work for the whole import: neither an old row count
/// nor a file full of opaque receipts may force an unbounded search.
fn verify_positions(
    range: std::ops::RangeInclusive<usize>,
    hints: &BTreeSet<(String, String)>,
    units: (i64, i64),
    pending: &mut BTreeSet<String>,
    key: &impl Fn(usize, &str, &str) -> String,
    budget: &mut usize,
) -> Result<bool, AppError> {
    let mut check = |a: &str, f: &str| -> Result<bool, AppError> {
        for n in range.clone() {
            *budget = budget.checked_sub(1).ok_or_else(conflicting_export)?;
            pending.remove(&key(n, a, f));
            if pending.is_empty() {
                return Ok(true);
            }
        }
        Ok(false)
    };
    for (a, f) in hints {
        if check(a, f)? {
            return Ok(true);
        }
    }
    let amounts = exact_spellings(units.0);
    for f in exact_spellings(units.1) {
        for a in &amounts {
            if check(a, &f)? {
                return Ok(true);
            }
        }
    }
    Ok(false)
}

pub(super) fn verified_generic(
    conn: &Connection,
    rows: &mut Vec<Fields>,
    records: &[Record],
    input: &[usize],
    matched: &[Option<Option<String>>],
    budget: &mut usize,
) -> Result<(), AppError> {
    // All incoming records here are exact. A direct id-less lookup can
    // only hit the actual fingerprint of that precise amount and fee.
    let mut spellings = BTreeMap::<_, BTreeSet<_>>::new();
    let mut direct = BTreeSet::new();
    for &i in input {
        let r = &records[i];
        if assets::class(&string(&r.fields, "asset")) == assets::Class::Bitcoin
            && !truthy(r.fields.get("external_id"))
        {
            spellings
                .entry(payment_key(&r.fields))
                .or_default()
                .insert((r.amount.to_string(), r.fee.to_string()));
            if let Some(Some(id)) = &matched[i] {
                direct.insert(id);
            }
        }
    }
    let mut groups = BTreeMap::<_, Vec<&Fields>>::new();
    for row in rows.iter() {
        let key = payment_key(row);
        if !truthy(row.get("external_id")) && spellings.contains_key(&key) {
            groups.entry(key).or_default().push(row);
        }
    }
    let mut unproven = BTreeSet::new();
    for (identity, group) in groups {
        let mut hints = spellings.remove(&identity).unwrap_or_default();
        let (asset, direction, amount, fee) = identity;
        let wallet = string(group[0], "wallet_id");
        let at = string(group[0], "occurred_at");
        let key = |n, amount: &str, fee: &str| {
            fingerprint_parts(
                &wallet,
                &occurrence(n),
                &at,
                &direction,
                &asset,
                amount,
                fee,
            )
        };
        let mut pending = BTreeSet::new();
        for row in &group {
            if direct.contains(&string(row, "id")) {
                continue;
            }
            let fp = string(row, "fingerprint");
            if let Some((a, f, exact)) = source_quantities(row) {
                if key(1, &a, &f) == fp {
                    if !exact {
                        unproven.insert(fp);
                    }
                    continue;
                }
                if exact {
                    hints.insert((a, f));
                }
            }
            if payment_position(&wallet, row).as_ref() != Some(&fp) {
                pending.insert(fp);
            }
        }
        if pending.is_empty() {
            continue;
        }
        if verify_positions(
            1..=group.len(),
            &hints,
            (amount, fee),
            &mut pending,
            &key,
            budget,
        )? {
            continue;
        }
        // A later position may outlive an earlier batch. At most the
        // original run's non-inserted rows can be missing after another
        // batch was rolled back. Old runs may lack rows_read.
        let mut bound = conn.prepare_cached(
            "SELECT MAX(COALESCE(b.rows_read - b.rows_inserted, b.rows_skipped + b.rows_updated))
             FROM import_batch_transactions bt
             JOIN import_batches b ON b.id=bt.batch_id WHERE bt.transaction_id=?1"
        ).map_err(database_error)?;
        let mut gaps = 0;
        for row in &group {
            if !pending.contains(&string(row, "fingerprint")) {
                continue;
            }
            let n = bound
                .query_row([string(row, "id")], |r| r.get::<_, Option<i64>>(0))
                .map_err(database_error)?;
            gaps = gaps.max(n.and_then(|n| usize::try_from(n).ok()).unwrap_or_default());
        }
        let last = group.len().saturating_add(gaps);
        if gaps > 0 {
            verify_positions(
                group.len() + 1..=last,
                &hints,
                (amount, fee),
                &mut pending,
                &key,
                budget,
            )?;
        }
        unproven.extend(pending);
    }
    rows.retain(|row| !unproven.contains(&string(row, "fingerprint")));
    Ok(())
}

/// Rows compared here already share their wallet and date. A statement
/// of fee inclusion may change, and must reach the normal fee review.
pub(super) fn payment_key(fields: &Fields) -> (String, String, i64, i64) {
    (
        string(fields, "asset"),
        string(fields, "direction"),
        integer_or_zero(fields.get("amount")),
        integer_or_zero(fields.get("fee")),
    )
}

fn includes_receipt(format: Format, old: &Fields, incoming: &Fields) -> bool {
    // A refund cannot acquire a price from a conflicting funding outpoint.
    // Output zero is an explicit index, even though its truth value is false.
    let funding = "swap_refund_funding_txid";
    let output = "swap_refund_funding_vout";
    if (truthy(old.get(funding))
        && truthy(incoming.get(funding))
        && old.get(funding) != incoming.get(funding))
        || matches!((old.get(output), incoming.get(output)),
            (Some(Sql::Integer(a)), Some(Sql::Integer(b))) if a != b)
    {
        return false;
    }
    // A hash identifies the payment even when extra columns were added.
    if truthy(old.get("payment_hash")) && truthy(incoming.get("payment_hash")) {
        return old.get("payment_hash") == incoming.get("payment_hash");
    }
    // A missing price can be supplied later. Two conflicting stated prices
    // cannot identify the same purchase without a provider reference.
    // A manual valuation is a book decision. Compare the original
    // assertions in the statement, never a derived total with that
    // valuation. This also covers a file which supplied only a rate.
    let original_price = string(old, "pricing_source_kind") == "manual_override"
        && matches!(format, Format::Csv | Format::Json)
        && serde_json::from_str::<Json>(&string(old, "raw_json")).is_ok_and(|raw| {
            ["fiat_value", "fiat_rate"].iter().any(|k| {
                raw.get(k)
                    .is_some_and(|v| v.is_number() || v.as_str().is_some_and(|s| !s.is_empty()))
            })
        });
    if !original_price {
        for field in ["fiat_currency", "fiat_rate_exact", "fiat_value_exact"] {
            let a = string(old, field);
            let b = string(incoming, field);
            if !a.is_empty() && !b.is_empty() && decimal(&a) != decimal(&b) {
                return false;
            }
        }
    }
    let cells = |fields: &Fields| {
        let mut raw = serde_json::from_str::<Json>(&string(fields, "raw_json")).ok()?;
        canonical_cells(format, &mut raw);
        let Json::Object(mut cells) = raw else {
            return None;
        };
        cells.retain(|name, value| match name.as_str() {
            "fiat_rate" | "fiat_value" | "fiat_currency" => original_price,
            "amount_includes_fee" | fee_convention::STAMP => false,
            "kind"
            | "description"
            | "counterparty"
            | "payment_hash"
            | "payment_hash_source"
            | "swap_refund_funding_txid"
            | "swap_refund_funding_vout" => !(value.is_null() || value.as_str() == Some("")),
            _ => true,
        });
        Some(cells)
    };
    let (Some(a), Some(b)) = (cells(old), cells(incoming)) else {
        return false;
    };
    // A book edit need not match the statement. In that case check
    // against the original text, and keep the edit during the merge.
    for field in ["kind", "description", "counterparty"] {
        // A River movement is classified only after the wallet is bound
        // to the platform and the address passes the book's network check.
        // Its original source and destination still have to match below.
        if format == Format::River
            && field == "kind"
            && string(old, field) == "river_activity"
            && matches!(string(incoming, field).as_str(), "withdrawal" | "deposit")
        {
            continue;
        }
        if truthy(old.get(field))
            && truthy(incoming.get(field))
            && old.get(field) != incoming.get(field)
            && !a.get(field).is_some_and(|v| {
                Some(v) == b.get(field) && v.as_str() == Some(string(incoming, field).as_str())
            })
        {
            return false;
        }
    }
    let (small, big) = if a.len() <= b.len() {
        (&a, &b)
    } else {
        (&b, &a)
    };
    (small.is_empty() == big.is_empty()) && small.iter().all(|(k, v)| big.get(k) == Some(v))
}

/// For generic rows the old fingerprint can still identify the rightful
/// recipient of an enrichment even when it now has another file ordinal.
pub(super) fn claim_payments(
    format: Format,
    rows: &[Fields],
    input: &[usize],
    matched: &mut [Option<Option<String>>],
    claimed: &mut BTreeMap<String, usize>,
    positions: &mut BTreeMap<usize, String>,
    records: &[Record],
) -> Result<(), AppError> {
    // Count complete receipts before resolving an added or removed column.
    // In particular a missing hash column does not prefer a stored payment
    // which happened to have an empty hash.
    type Receipts<'a> = BTreeMap<Proof, Vec<&'a Fields>>;
    let mut candidates = BTreeMap::<_, BTreeMap<String, Receipts<'_>>>::new();
    for row in rows {
        if !truthy(row.get("external_id")) && !claimed.contains_key(&string(row, "id")) {
            if let Some(key) = proof(format, row) {
                candidates
                    .entry(payment_key(row))
                    .or_default()
                    .entry(string(row, "payment_hash"))
                    .or_default()
                    .entry(key)
                    .or_default()
                    .push(row);
            }
        }
    }
    if candidates.is_empty() {
        return Ok(());
    }
    let mut copies = BTreeMap::<Proof, Vec<usize>>::new();
    for &i in input {
        if matched[i]
            .as_ref()
            .and_then(Option::as_ref)
            .is_some_and(|id| claimed.get(id) == Some(&i))
        {
            continue;
        }
        let fields = &records[i].fields;
        if candidates.contains_key(&payment_key(fields)) {
            let key = proof(format, fields).ok_or_else(conflicting_export)?;
            copies.entry(key).or_default().push(i);
        }
    }
    for indices in copies.into_values() {
        let fields = &records[indices[0]].fields;
        let by_hash = &candidates[&payment_key(fields)];
        let hash = string(fields, "payment_hash");
        let groups = if hash.is_empty() {
            // Dropping a column cannot prefer the old empty-hash rows.
            by_hash.values().collect::<Vec<_>>()
        } else if let Some(matches) = by_hash.get(&hash).or_else(|| by_hash.get("")) {
            // A real hash match takes precedence over an unknown hash.
            vec![matches]
        } else {
            // Distinct known hashes prove separate payments.
            continue;
        };
        let mut compatible = groups
            .into_iter()
            .flat_map(BTreeMap::values)
            .filter(|rows| includes_receipt(format, rows[0], fields));
        let prior = compatible.next().ok_or_else(conflicting_export)?;
        if compatible.next().is_some() {
            return Err(conflicting_export());
        }
        // Identical positions can absorb an added export column. An actual
        // enrichment, such as a new price, needs one definite recipient.
        if (prior.len() > 1 || indices.len() > 1)
            && extra_fields(format, prior[0]) != extra_fields(format, fields)
        {
            return Err(conflicting_export());
        }
        for (&i, &row) in indices.iter().zip(prior) {
            let id = string(row, "id");
            if claimed.insert(id.clone(), i).is_some() {
                return Err(conflicting_export());
            }
            matched[i] = Some(Some(id));
            positions.insert(i, string(row, "fingerprint"));
        }
    }
    Ok(())
}
