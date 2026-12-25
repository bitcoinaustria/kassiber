//! One observed wallet entry. No draft, paired display amount, or live lookup.
use super::*;
use kassiber_custody::{codec, components::review};
use kassiber_setup::{networks, Sources};
use std::fmt::Write;

#[derive(Clone, Copy, PartialEq, Eq)]
enum Amounts {
    Original,
    Both,
    EuroOnly,
}

fn unavailable() -> AppError {
    AppError::new(
        "transaction_confirmation_unavailable",
        "Select a confirmed transaction in the active book.",
    )
}

fn document(
    conn: &Connection,
    options: &Value,
    stamp: String,
    amounts: Amounts,
) -> Result<(Document, bool)> {
    let lang = match text(options, "language").as_str() {
        "de" => Lang::De,
        "de-DE" => Lang::DeDe,
        "de-CH" => Lang::DeCh,
        "en" => Lang::En,
        _ => return Err(unavailable()),
    };
    let (workspace, profile) = kassiber_setup::references::scope(conn, &Value::Null)?;
    if value(options, "workspace_id") != value(&workspace, "id")
        || value(options, "profile_id") != value(&profile, "id")
    {
        return Err(unavailable());
    }
    let id = get(options, "transaction_id")
        .and_then(|v| match v {
            Value::Str(v) => v.as_str(),
            _ => None,
        })
        .filter(|id| !id.is_empty())
        .ok_or_else(unavailable)?;
    let profile = text(&profile, "id");
    // Match the exact leg, even for two wallets sharing an on-chain transaction.
    let entries = rows(
        conn,
        "SELECT t.id,t.direction,t.amount,t.fee,t.amount_includes_fee,t.asset,
          t.fiat_currency,t.fiat_rate_exact,t.fiat_rate,t.fiat_value_exact,t.fiat_value,
          t.occurred_at,t.confirmed_at,t.external_id_kind,t.external_id,t.payment_hash,t.raw_json,
          w.kind AS wallet_kind,w.config_json AS wallet_config_json,
          o.fee_attribution AS observation_fee_attribution
        FROM transactions t JOIN wallets w ON w.id=t.wallet_id AND w.profile_id=t.profile_id
        LEFT JOIN chain_observation_provenance o ON o.transaction_id=t.id
        WHERE t.id=? AND t.workspace_id=? AND t.profile_id=? AND t.excluded=0
          AND t.confirmed_at IS NOT NULL AND t.direction IN ('inbound','outbound')
          AND lower(trim(coalesce(t.kind,''))) NOT IN ('fee','lost','stolen')
          AND lower(trim(coalesce(t.kind_override,''))) NOT IN ('fee','lost','stolen')
          AND typeof(t.amount)='integer' AND t.amount>0 AND typeof(t.fee)='integer' AND t.fee>=0
          AND t.amount_includes_fee IN (0,1)
          AND lower(trim(coalesce(t.review_status,''))) IN ('','completed','complete')
          AND NOT EXISTS (SELECT 1 FROM journal_quarantines q WHERE q.transaction_id=t.id)",
        [id, &text(&workspace, "id"), &profile],
    )?;
    let [entry] = entries.as_slice() else {
        return Err(unavailable());
    };
    networks::require_accounting(conn, &profile)?;
    let binding = networks::binding_for(conn, &profile)?;
    networks::guard_observation_with_binding(binding.as_ref(), entry, "transaction_confirmation")?;
    let network = networks::evidence(entry)
        .0
        .or_else(|| binding.map(|b| text(&b, "environment")));
    let entry = split_debit(conn, &profile, entry)?;
    build(&entry, lang, network.as_deref(), stamp, amounts)
}

fn unsplit() -> AppError {
    AppError::new(
        "transaction_confirmation_unsplit_debit",
        "Only the total debit is known. A confirmation requires the payment amount before fees.",
    )
}

/// A BTCPay wallet-history send states only its net debit. The transaction's
/// inputs and outputs, once the book holds them (a stored or looked-up
/// reference; nothing is asked here), say what part was the miner fee: the
/// entry with that fee stated, for this document alone. The booked row keeps
/// its amounts. Any other entry is returned as it is.
fn split_debit<'a>(
    conn: &Connection,
    profile: &str,
    entry: &'a Value,
) -> Result<std::borrow::Cow<'a, Value>> {
    use kassiber_wallets::freshness::{graph, sources};
    use std::borrow::Cow;
    if text(entry, "asset") != "BTC"
        || text(entry, "direction") != "outbound"
        || int(entry, "fee") != 0
        || int(entry, "amount_includes_fee") != 1
        || !matches!(value(entry, "observation_fee_attribution"), Value::Null)
        || !sources::btcpay_chain_history(
            &text(entry, "wallet_kind"),
            &text(entry, "wallet_config_json"),
        )
    {
        return Ok(Cow::Borrowed(entry));
    }
    let row = codec::to_json(entry);
    let txid = kassiber_custody::interpretation::confirmation_txid(&row).map(str::to_lowercase);
    kassiber_custody::journal_support::clear_memos();
    let (Some(txid), Ok((chain, network))) = (txid, kassiber_custody::evidence::scope(&row)) else {
        return Ok(Cow::Borrowed(entry));
    };
    if chain != "bitcoin" {
        return Ok(Cow::Borrowed(entry));
    }
    match graph::stored_payment(conn, profile, &network, &txid, int(entry, "amount"))? {
        graph::StoredPayment::Split { fee_msat } => Ok(Cow::Owned(with_fee(entry, fee_msat)?)),
        graph::StoredPayment::Refused => Ok(Cow::Borrowed(entry)),
        graph::StoredPayment::Unknown => {
            Err(unsplit().with_details(dict([("needs", s("transaction_graph"))])))
        }
    }
}

/// The entry with `fee_msat` split off its debit. A stored total was the value
/// of the whole debit, so it becomes a unit rate before the amount changes.
fn with_fee(entry: &Value, fee_msat: i64) -> Result<Value> {
    let mut split = entry.clone();
    if transaction_csv::optional(entry, "fiat_rate_exact", "fiat_rate")?.is_none() {
        if let Some(total) = transaction_csv::optional(entry, "fiat_value_exact", "fiat_value")? {
            let rate = total
                .div(&crate::btc(int(entry, "amount"))?, &DECIMAL)
                .map_err(arithmetic)?;
            kassiber_envelope::set(&mut split, "fiat_rate_exact", s(rate.to_string()));
        }
    }
    kassiber_envelope::set(&mut split, "fee", Value::Int(fee_msat.into()));
    Ok(split)
}

// Match the transaction report's stored rate precedence. A stored total
// values the principal (or the fee on a fee-only row).
fn euro_equivalent(entry: &Value, principal: i64) -> Option<Decimal> {
    if kassiber_store::price_currency::currency_code(&text(entry, "fiat_currency")) != "EUR" {
        return None;
    }
    let units = crate::btc(principal).ok()?;
    let equivalent = match transaction_csv::optional(entry, "fiat_rate_exact", "fiat_rate").ok()? {
        Some(rate) => units.mul(&rate, &DECIMAL).ok()?,
        None => transaction_csv::optional(entry, "fiat_value_exact", "fiat_value").ok()??,
    };
    equivalent.is_positive().then_some(equivalent)
}

fn build(
    entry: &Value,
    lang: Lang,
    network: Option<&str>,
    stamp: String,
    amounts: Amounts,
) -> Result<(Document, bool)> {
    let tr = |en: &'static str, de: &'static str| if lang.german() { de } else { en };
    let row = codec::to_json(entry);
    let incoming = row["direction"] == "inbound";
    let movement = review::boundary_amounts(&row).map_err(|_| unavailable())?;
    let principal = movement["principal_msat"]
        .as_i64()
        .filter(|n| *n > 0)
        .ok_or_else(unavailable)?;
    let fee = movement["fee_msat"].as_i64().ok_or_else(unavailable)?;
    let total = movement["wallet_movement_msat"]
        .as_i64()
        .ok_or_else(unavailable)?;
    let asset = row["asset"]
        .as_str()
        .filter(|a| {
            (1..=12).contains(&a.len())
                && a.bytes()
                    .all(|c| c.is_ascii_uppercase() || c.is_ascii_digit() || c == b'-')
        })
        .ok_or_else(unavailable)?;
    let asset = if asset == "LBTC" { "L-BTC" } else { asset };
    let quantity = |n: i64| -> Result<String> {
        Ok(lang.number(&crate::btc(n)?, if n % 1000 == 0 { 8 } else { 11 }))
    };
    let time = |key: &str| -> Result<String> {
        let v = row[key]
            .as_str()
            .and_then(kassiber_pytext::iso_datetime)
            .ok_or_else(unavailable)?;
        if v.offset_us.is_none() {
            return Err(unavailable());
        }
        let at = review::canonical_timestamp(&row[key]).map_err(|_| unavailable())?;
        if at.as_str() <= "1970-01-01T00:00:00Z" {
            return Err(unavailable());
        }
        Ok(format!("{} {} UTC", lang.date(&at), &at[11..19]))
    };
    let occurred = time("occurred_at")?;
    let confirmed = time("confirmed_at")?;
    let network_name = match network {
        Some("main") => "Mainnet",
        Some("test") if asset == "L-BTC" => "Liquid Testnet",
        Some("test") => "Testnet3",
        Some("testnet4") => "Testnet4",
        Some("signet") => "Signet",
        Some("regtest") => "Regtest",
        _ => tr("Unspecified", "Nicht angegeben"),
    };
    let test = matches!(network, Some("test" | "testnet4" | "signet" | "regtest"));
    if kassiber_custody::interpretation::confirmation_has_unsplit_debit(&row) {
        kassiber_custody::journal_support::clear_memos();
        return Err(unsplit());
    }
    let txid = kassiber_custody::interpretation::confirmation_txid(&row);
    let method = if review::is_platform_row(&row) {
        tr("Platform", "Plattform")
    } else if asset == "L-BTC" {
        "Liquid"
    } else if asset == "BTC" && review::protocol_scope(&row).0 == "lightning" {
        "Lightning"
    } else if asset == "BTC" && txid.is_some() {
        "Bitcoin"
    } else {
        tr("Wallet entry", "Walletbuchung")
    };
    kassiber_custody::journal_support::clear_memos();
    let section = |id, title: &str, blocks| Section {
        id,
        title: title.into(),
        lead: String::new(),
        page_break: false,
        landscape: false,
        blocks,
    };
    let item = |key, label: &str, v: String, detail: &str| Kpi {
        key,
        label: label.into(),
        value: Cell::Text(v),
        detail: detail.into(),
        accent: false,
    };
    let line = |key, label: &str, v: String| fact(key, label, Cell::Text(v));
    let heading = if incoming {
        tr("Incoming payment", "Zahlungseingang")
    } else {
        tr("Outgoing payment", "Zahlungsausgang")
    };
    let eur = euro_equivalent(entry, principal);
    let euro_text = || -> Result<String> {
        let amount = eur.as_ref().ok_or_else(unavailable)?;
        let cent = Decimal::from_parts(false, 1u32.into(), -2).map_err(arithmetic)?;
        if amount < &cent {
            return Ok(format!("< {}", lang.number(&cent, 2)));
        }
        Ok(lang.number(amount, 2))
    };
    let euro_only = amounts == Amounts::EuroOnly;
    let euro_label = tr("Euro equivalent", "Euro-Gegenwert");
    let overview = section(
        "overview",
        heading,
        vec![Block::Kpis(vec![
            item(
                "amount",
                if euro_only {
                    euro_label
                } else if incoming {
                    tr("Amount received", "Empfangener Betrag")
                } else {
                    tr("Amount sent", "Gesendeter Betrag")
                },
                if euro_only {
                    euro_text()?
                } else {
                    quantity(principal)?
                },
                if euro_only { "EUR" } else { asset },
            ),
            item(
                "method",
                tr("Payment method", "Zahlungsweg"),
                method.into(),
                "",
            ),
            item("status", "Status", tr("Confirmed", "Bestätigt").into(), ""),
        ])],
    );
    let mut facts = vec![
        line("date", tr("Transaction time", "Transaktionszeit"), occurred),
        line("confirmed", tr("Confirmed at", "Bestätigt am"), confirmed),
        line("network", tr("Network", "Netzwerk"), network_name.into()),
    ];
    if amounts == Amounts::Both {
        facts.push(line("eur", euro_label, format!("{} EUR", euro_text()?)));
    }
    if !euro_only && fee > 0 {
        facts.push(line(
            "fee",
            tr("Recorded fee", "Erfasste Gebühr"),
            format!("{} {asset}", quantity(fee)?),
        ));
    }
    let mut details = vec![Block::Facts(facts)];
    if !euro_only && !incoming {
        details.push(Block::Facts(vec![line(
            "wallet_debit",
            tr("Total debited", "Gesamte Abbuchung"),
            format!("{} {asset}", quantity(total)?),
        )]));
    }
    // A non-chain entry gets a book-local reference. Never emit arbitrary provider IDs.
    let mut references = vec![];
    if let Some(txid) = txid {
        references.push(line(
            "txid",
            tr("Transaction ID", "Transaktions-ID"),
            txid.into(),
        ));
    }
    let digest = Sha256::digest(format!("kassiber/transaction/1/{}", text(entry, "id")));
    references.push(line(
        "reference",
        tr("Entry reference", "Buchungsreferenz"),
        format!("KSB-{}", &format!("{digest:X}")[..16]),
    ));
    let doc = Document {
        kind: "transaction_confirmation",
        title: tr("Transaction confirmation", "Transaktionsbestätigung").into(),
        book: String::new(),
        kicker: String::new(),
        period: String::new(),
        period_start: String::new(),
        period_end: String::new(),
        generated_at: stamp,
        input_version: None,
        fiat: String::new(),
        country: String::new(),
        lang,
        watermark: test.then(|| tr("TEST NETWORK", "TESTNETZ").into()),
        privacy_mode: false,
        sections: vec![
            overview,
            section(
                "booking",
                tr("Transaction details", "Buchungsdetails"),
                details,
            ),
            section(
                "reference",
                tr("References", "Referenzen"),
                vec![Block::Facts(references)],
            ),
        ],
    };
    Ok((doc, eur.is_some()))
}

pub(crate) struct Rendered {
    pub(crate) pdf: Vec<u8>,
    pub(crate) generated_at: String,
    svg: String,
    lang: Lang,
    eur_available: bool,
}

pub(crate) fn render(
    conn: &Connection,
    options: &Value,
    sources: &dyn Sources,
) -> Result<Rendered> {
    let invalid = || AppError::new("validation", "Invalid transaction confirmation options");
    let Value::Dict(fields) = options else {
        return Err(invalid());
    };
    // document() checks all four required fields against the active book.
    let amounts = match get(options, "amounts") {
        None if fields.len() == 4 => Amounts::Original,
        Some(Value::Str(mode)) if fields.len() == 5 => match mode.as_str() {
            Some("original") => Amounts::Original,
            Some("both") => Amounts::Both,
            Some("eur") => Amounts::EuroOnly,
            _ => return Err(invalid()),
        },
        _ => return Err(invalid()),
    };
    let (doc, eur_available) = document(conn, options, sources.now(conn)?, amounts)?;
    let (bytes, svg) = kassiber_pdf::engine::render_sheet(print_document(&doc)?)
        .map_err(|_| AppError::new("report_preview_failed", "Could not render the confirmation"))?;
    if bytes.len() > 2 * 1024 * 1024 || svg.len() > 4 * 1024 * 1024 {
        return Err(unavailable());
    }
    Ok(Rendered {
        pdf: bytes,
        generated_at: doc.generated_at,
        svg,
        lang: doc.lang,
        eur_available,
    })
}

impl Rendered {
    pub(crate) fn preview(self) -> Value {
        let mut hex = String::with_capacity(self.pdf.len() * 2);
        for b in self.pdf {
            write!(hex, "{b:02x}").expect("write to string");
        }
        let mut preview = dict([
            ("pages", Value::Int(1.into())),
            ("language", s(self.lang.code())),
            ("eur_available", Value::Bool(self.eur_available)),
            (
                "sheets",
                Value::List(vec![dict([
                    ("page", Value::Int(1.into())),
                    ("svg", s(self.svg)),
                ])]),
            ),
            ("pdf_hex", s(hex)),
        ]);
        // Text only. The desktop makes the check code when it saves these bytes.
        if let Some(labels) = crate::verify_qr::confirmation_labels() {
            kassiber_envelope::set(&mut preview, "verify_labels", s(labels));
        }
        preview
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    fn payment(direction: &str, amount: i64, inclusive: bool) -> Value {
        codec::from_json(&json!({
            "id": "private-row", "direction": direction, "amount": amount,
            "fee": 1, "amount_includes_fee": i64::from(inclusive), "asset": "BTC",
            "occurred_at": "2026-03-01T00:10:01+01:00",
            "confirmed_at": "2026-03-01T00:22:05+01:00",
            "external_id_kind": null, "external_id": "ab".repeat(32),
            "wallet_kind": "lnd", "wallet": "private-wallet", "note": "private-note"
        }))
        .unwrap()
    }

    fn amount(doc: &Document) -> &Kpi {
        let Block::Kpis(items) = &doc.sections[0].blocks[0] else {
            panic!()
        };
        &items[0]
    }

    fn detail<'a>(doc: &'a Document, key: &str) -> Option<&'a Cell> {
        doc.sections[1].blocks.iter().find_map(|block| {
            let Block::Facts(rows) = block else {
                return None;
            };
            rows.iter().find(|f| f.key == key).map(|f| &f.value)
        })
    }

    #[test]
    fn only_a_typed_txid_reaches_the_print_layout() {
        let root = tempfile::tempdir().unwrap();
        let book = kassiber_store::Book::create(&root.path().join("book"), None).unwrap();
        let conn = book.connection();
        conn.execute_batch(include_str!("../../tests/data/book.sql"))
            .unwrap();
        let options = dict([
            ("workspace_id", s("ws")),
            ("profile_id", s("p")),
            ("transaction_id", s("in")),
            ("language", s("en")),
        ]);
        let id = "ab".repeat(32);
        let other_id = "cd".repeat(32);
        let hash = id.to_ascii_uppercase();
        conn.execute(
            "UPDATE transactions SET confirmed_at=occurred_at, external_id_kind='txid',
             external_id=? WHERE id='in'",
            [&id],
        )
        .unwrap();
        let layout = |wallet: &str, raw: serde_json::Value, payment_hash: Option<&str>| {
            conn.execute("UPDATE wallets SET kind=? WHERE id='cold'", [wallet])
                .unwrap();
            conn.execute(
                "UPDATE transactions SET raw_json=?,payment_hash=? WHERE id='in'",
                (raw.to_string(), payment_hash),
            )
            .unwrap();
            let (doc, _) = document(
                conn,
                &options,
                "2026-03-01T10:00:00Z".into(),
                Amounts::Original,
            )
            .unwrap();
            let print = print_document(&doc).unwrap();
            assert_eq!(
                get(value(&print.data, "meta"), "kassiber_version").cloned(),
                build_version().map(s)
            );
            assert_eq!(
                get(value(&print.data, "meta"), "kassiber_commit").cloned(),
                build_commit().map(s)
            );
            format!("{:?}", print.data)
        };
        let public = layout("address", json!({"txid":id}), None);
        assert!(public.contains("Bitcoin") && public.contains(&id));
        let lightning = layout("lnd", json!({}), None);
        assert!(lightning.contains("Lightning") && !lightning.contains(&id));
        for (wallet, raw, payment_hash) in [
            (
                "strike",
                json!({"_strike_lightning": true, "Transaction Hash":id}),
                None,
            ),
            (
                "river",
                json!({"Method":"Bitcoin","Transaction ID":id}),
                Some(hash.as_str()),
            ),
            ("binance", json!({"network":"LIGHTNING"}), None),
            (
                "custom",
                json!({"txid":id, "normalized_network":"lightning"}),
                None,
            ),
            ("custom", json!({"txid":id}), Some(hash.as_str())),
            ("custom", json!({"payment_hash":hash}), None),
            ("custom", json!({"Payment Hash":id}), None),
            ("custom", json!({"tx":{"paymentHash":hash}}), None),
            ("address", json!({"txid":other_id}), None),
        ] {
            let shown = layout(wallet, raw, payment_hash);
            assert!(
                !shown.contains(&id) && !shown.contains(&hash) && !shown.contains(&other_id),
                "{wallet}"
            );
        }

        conn.execute(
            "UPDATE wallets SET config_json=? WHERE id='cold'",
            [json!({"exchange_platform_binding": "river"}).to_string()],
        )
        .unwrap();
        let bound = layout("custom", json!({"Method":"Lightning"}), None);
        assert!(bound.contains("Platform") && !bound.contains(&id));
        conn.execute_batch("UPDATE transactions SET external_id_kind=NULL WHERE id='in'")
            .unwrap();
        assert!(!layout("kraken", json!({"txid":id}), None).contains(&id));

        conn.execute_batch(
            "UPDATE transactions SET asset='LBTC', external_id_kind='txid' WHERE id='in'",
        )
        .unwrap();
        let liquid = layout(
            "descriptor",
            json!({"chain":"liquid", "network":"liquidv1", "normalized_network":"liquid",
                   "txid":id, "asset_id":other_id}),
            None,
        );
        assert!(liquid.contains("Liquid") && liquid.contains(&id));
    }

    #[test]
    fn test_network_name_follows_the_payment_chain() {
        for (asset, name) in [("BTC", "Testnet3"), ("LBTC", "Liquid Testnet")] {
            let mut entry = payment("inbound", 100_000, false);
            kassiber_envelope::set(&mut entry, "asset", s(asset));
            kassiber_envelope::set(&mut entry, "wallet_kind", s("descriptor"));
            let (doc, _) = build(
                &entry,
                Lang::En,
                Some("test"),
                String::new(),
                Amounts::Original,
            )
            .unwrap();
            assert_eq!(detail(&doc, "network"), Some(&Cell::Text(name.into())));
            assert!(doc.watermark.is_some());
        }
    }

    #[test]
    fn euro_is_opt_in_and_values_only_the_payment() {
        let mut entry = payment("outbound", 100_000_000_001, true);
        for (key, v) in [
            ("fiat_currency", "eur"),
            ("fiat_rate_exact", "76000.1234"),
            ("fiat_rate", "99999"),
        ] {
            kassiber_envelope::set(&mut entry, key, s(v));
        }
        let (plain, available) =
            build(&entry, Lang::De, None, String::new(), Amounts::Original).unwrap();
        assert!(available);
        assert!(detail(&plain, "eur").is_none());
        assert_eq!(plain.sections.len(), 3);
        let (priced, _) = build(&entry, Lang::De, None, String::new(), Amounts::Both).unwrap();
        assert_eq!(
            detail(&priced, "eur"),
            Some(&Cell::Text("76.000,12 EUR".into()))
        );

        for (amount_msat, inclusive) in [(1, false), (2, true)] {
            let mut total = payment("outbound", amount_msat, inclusive);
            kassiber_envelope::set(&mut total, "fiat_currency", s("EUR"));
            kassiber_envelope::set(&mut total, "fiat_value_exact", s("21.50"));
            let (priced, _) = build(&total, Lang::En, None, String::new(), Amounts::Both).unwrap();
            assert_eq!(
                detail(&priced, "eur"),
                Some(&Cell::Text("21.50 EUR".into()))
            );
            for currency in ["USD", ""] {
                kassiber_envelope::set(&mut total, "fiat_currency", s(currency));
                for mode in [Amounts::Both, Amounts::EuroOnly] {
                    assert!(build(&total, Lang::En, None, String::new(), mode).is_err());
                }
            }
        }
    }

    /// A BTCPay debit is priced as a whole; once its miner fee is known, the
    /// payment keeps its share of the total only.
    #[test]
    fn a_fee_split_off_a_debit_takes_its_share_of_the_total() {
        let mut debit = payment("outbound", 200_000_000, true);
        kassiber_envelope::set(&mut debit, "fee", Value::Int(0.into()));
        kassiber_envelope::set(&mut debit, "fiat_currency", s("EUR"));
        kassiber_envelope::set(&mut debit, "fiat_value_exact", s("200"));
        let split = with_fee(&debit, 50_000_000).unwrap();
        let (doc, _) = build(&split, Lang::En, None, String::new(), Amounts::Both).unwrap();
        assert_eq!(detail(&doc, "eur"), Some(&Cell::Text("150.00 EUR".into())));
        // A stored rate already values the payment alone.
        kassiber_envelope::set(&mut debit, "fiat_rate_exact", s("80000"));
        let split = with_fee(&debit, 50_000_000).unwrap();
        let (doc, _) = build(&split, Lang::En, None, String::new(), Amounts::Both).unwrap();
        assert_eq!(detail(&doc, "eur"), Some(&Cell::Text("120.00 EUR".into())));
    }

    #[test]
    fn euro_only_discloses_just_the_principal_in_euros() {
        for (direction, msat, expected) in [
            ("outbound", 100_000_000_001, "78.000,00"),
            ("inbound", 50_000_000_000, "39.000,00"),
            ("inbound", 1, "< 0,01"),
        ] {
            let mut entry = payment(direction, msat, true);
            kassiber_envelope::set(&mut entry, "fiat_currency", s("EUR"));
            kassiber_envelope::set(&mut entry, "fiat_rate_exact", s("78000"));
            let (doc, _) = build(&entry, Lang::De, None, String::new(), Amounts::EuroOnly).unwrap();
            assert_eq!(amount(&doc).value, Cell::Text(expected.into()));
            assert_eq!(amount(&doc).detail, "EUR");
            for key in ["eur", "fee", "wallet_debit"] {
                assert!(detail(&doc, key).is_none());
            }
            assert!(!format!("{doc:?}").contains("BTC"));
        }
    }

    #[test]
    fn outbound_debit_counts_a_one_msat_fee_once() {
        for (amount_msat, inclusive) in [(100_000, false), (100_001, true)] {
            let entry = payment("outbound", amount_msat, inclusive);
            let (doc, _) = build(
                &entry,
                Lang::En,
                Some("main"),
                String::new(),
                Amounts::Original,
            )
            .unwrap();
            assert_eq!(doc.sections[0].title, "Outgoing payment");
            assert_eq!(amount(&doc).value, Cell::Text("0.00000100".into()));
            assert_eq!(
                detail(&doc, "fee"),
                Some(&Cell::Text("0.00000000001 BTC".into()))
            );
            assert_eq!(
                detail(&doc, "wallet_debit"),
                Some(&Cell::Text("0.00000100001 BTC".into()))
            );
            assert!(doc.watermark.is_none());
        }
    }

    #[test]
    fn incoming_keeps_exact_credit_utc_and_only_the_public_fields() {
        let entry = payment("inbound", 100_001, false);
        let (doc, _) = build(
            &entry,
            Lang::De,
            Some("signet"),
            String::new(),
            Amounts::Original,
        )
        .unwrap();
        assert_eq!(doc.sections[0].title, "Zahlungseingang");
        assert_eq!(amount(&doc).value, Cell::Text("0,00000100001".into()));
        assert_eq!(amount(&doc).detail, "BTC");
        assert!(detail(&doc, "wallet_debit").is_none());
        assert_eq!(
            detail(&doc, "confirmed"),
            Some(&Cell::Text("28.02.2026 23:22:05 UTC".into()))
        );
        assert_eq!(doc.watermark.as_deref(), Some("TESTNETZ"));
        let shown = format!("{doc:?}");
        assert!(shown.contains("KSB-"));
        assert!(!shown.contains("private-"));
        assert!(!shown.contains(&"ab".repeat(32)));
    }

    /// BTCPay's wallet history states one net debit. Once the book holds the
    /// transaction's inputs and outputs, the confirmation names the payment and
    /// the miner fee, and the booked row keeps its amounts.
    #[test]
    fn a_btcpay_send_is_confirmed_once_its_transaction_is_known() {
        let root = tempfile::tempdir().unwrap();
        let book = kassiber_store::Book::create(&root.path().join("book"), None).unwrap();
        let c = book.connection();
        c.execute_batch(include_str!("../../tests/data/book.sql"))
            .unwrap();
        let txid = "ab".repeat(32);
        c.execute_batch(&format!(
            r#"UPDATE wallets SET config_json='{{"sync_source":"btcpay","backend":"shop","store_id":"s","payment_method_id":"BTC-CHAIN","chain":"bitcoin","network":"main"}}' WHERE id='cold';
            UPDATE transactions SET confirmed_at=occurred_at, amount=41000000, fee=0, amount_includes_fee=1,
             external_id='{txid}', external_id_kind='txid', raw_json='{{"TransactionId":"{txid}"}}' WHERE id='out';"#
        ))
        .unwrap();
        let options = dict([
            ("workspace_id", s("ws")),
            ("profile_id", s("p")),
            ("transaction_id", s("out")),
            ("language", s("en")),
        ]);
        let issue = || {
            document(
                c,
                &options,
                "2026-03-01T10:00:00Z".into(),
                Amounts::Original,
            )
        };
        let refused = |why: &str, needs_graph: bool| {
            let error = issue().unwrap_err();
            assert_eq!(
                error.code, "transaction_confirmation_unsplit_debit",
                "{why}"
            );
            assert_eq!(error.details.is_some(), needs_graph, "{why}");
        };
        refused("nothing known about the transaction", true);
        let cache = |input: i64, outputs: &[i64]| {
            let vout: Vec<_> = outputs
                .iter()
                .map(|v| json!({"scriptpubkey": "0014aa", "value": v}))
                .collect();
            let raw = json!({"txid": txid, "vout": vout, "vin": [
                {"txid": "cd".repeat(32), "vout": 0, "prevout": {"scriptpubkey": "0014bb", "value": input}}]});
            c.execute(
                "INSERT OR REPLACE INTO transaction_graph_cache(schema_version,chain,network,txid,payload_json,created_at,updated_at)
                 VALUES(2,'bitcoin','main',?,?,'2025','2025')",
                [&txid, &raw.to_string()],
            )
            .unwrap();
        };
        // Another wallet funded part of it: the debit is not payment plus fee.
        cache(90_000, &[55_000, 34_000]);
        refused("a shared transaction", false);
        // 40,000 sat paid, 19,000 sat change, 1,000 sat fee.
        cache(60_000, &[40_000, 19_000]);
        let (doc, _) = issue().unwrap();
        assert_eq!(amount(&doc).value, Cell::Text("0.00040000".into()));
        for (key, shown) in [
            ("fee", "0.00001000 BTC"),
            ("wallet_debit", "0.00041000 BTC"),
        ] {
            assert_eq!(detail(&doc, key), Some(&Cell::Text(shown.into())));
        }
        let stored: (i64, i64) = c
            .query_row(
                "SELECT amount, fee FROM transactions WHERE id='out'",
                [],
                |r| Ok((r.get(0)?, r.get(1)?)),
            )
            .unwrap();
        assert_eq!(stored, (41_000_000, 0));

        // Any other wallet's gross debit stays unsplit.
        c.execute_batch("UPDATE wallets SET kind='kraken' WHERE id='cold'")
            .unwrap();
        refused("a platform's total", false);
    }
}
