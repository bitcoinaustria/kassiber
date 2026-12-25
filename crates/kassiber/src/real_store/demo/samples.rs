//! Local sample inputs. No sync backend, live credential or remote lookup.
use super::{sql_error, AppError, Connection, Path};
use kassiber_envelope::{dict, s};
use kassiber_pyjson::Value;
use kassiber_store::{rusqlite::params, write_transaction};
use kassiber_transactions::{btcpay_records, Scope};
use kassiber_wallets::{btcpay::setup, config};
use serde_json::json;

/// Start with an empty book so none of the roastery's evidence, other profiles,
/// filed reports or commercial activity can turn up in the personal sample.
pub(super) fn private(root: &Path) -> Result<(), AppError> {
    let book = kassiber_store::Book::create(root, None).map_err(super::super::error)?;
    let conn = write_transaction(book.connection()).map_err(sql_error)?;
    conn.execute_batch(
        r#"INSERT INTO settings(key,value) VALUES
            ('context_workspace','private-demo'),('context_profile','personal'),
            ('backend_bootstrap_mode','manual'),
            ('bootstrap_backend_tombstones','["fulcrum","liquid","liquid-blockstream","mempool"]');
        INSERT INTO workspaces(id,label,created_at)
            VALUES('private-demo','Demo Private','2024-01-01T00:00:00Z');
        INSERT INTO profiles(id,workspace_id,label,fiat_currency,tax_country,gains_algorithm,
            tax_long_term_days,disposal_order,journal_input_version,created_at)
            VALUES('personal','private-demo','Demo Private','EUR','at','MOVING_AVERAGE_AT',
                   9223372036854775807,'taxable_first',1,'2024-01-01T00:00:00Z');
        INSERT INTO accounts(id,workspace_id,profile_id,code,label,account_type,asset,created_at)
            VALUES ('savings','private-demo','personal','savings','Long-term savings','asset','BTC','2024-01-01T00:00:00Z'),
                   ('pocket','private-demo','personal','pocket','Everyday wallet','asset','BTC','2024-01-01T00:00:00Z');
        INSERT INTO wallets(id,workspace_id,profile_id,account_id,label,kind,config_json,created_at)
            SELECT id, workspace_id, profile_id, id, label, 'custom',
              '{"chain":"bitcoin","network":"regtest","source_format":"custom_csv","last_synced_at":"2026-11-30T12:00:00Z"}',
              created_at FROM accounts WHERE profile_id='personal';"#,
    ).map_err(sql_error)?;

    // Monthly sample EUR/BTC prices, in whole thousands. Quantities are in
    // thousand-sat steps, so every example has an exact price in cents.
    let prices = [
        39, 43, 61, 59, 57, 64, 55, 53, 54, 60, 76, 91, 94, 92, 82, 77, 89, 92, 99, 101, 96, 93,
        82, 78, 81, 69, 64, 71, 74, 68, 72, 76, 81, 84, 87,
    ];
    for (i, price) in prices.into_iter().enumerate() {
        let month = format!("{}-{:02}", 2024 + i / 12, 1 + i % 12);
        let date = format!("{month}-01T00:00:00Z");
        let rate = price * 1000;
        conn.execute(
            "INSERT INTO rates_cache(pair,timestamp,rate,rate_exact,source,fetched_at,granularity,method)
             VALUES('BTC-EUR',?1,?2,?3,'regtest-demo-synthetic',?1,'monthly','sample')",
            params![date,rate,rate.to_string()],
        ).map_err(sql_error)?;
        let entry = |day: u8, wallet: &str, kind: &str, units: i64, description: &str| {
            let when = format!("{month}-{day:02}T11:30:00Z");
            sample_entry(&conn, wallet, &when, kind, units, price, description)
        };
        entry(3, "savings", "buy", 250, "Monthly savings plan")?;
        if i % 3 == 0 {
            entry(5, "pocket", "buy", 120, "Everyday budget")?;
        }
        let (units, label) = [
            (9, "Coffee and cake"),
            (24, "Train ticket"),
            (18, "Bookshop"),
            (35, "Farmers' market"),
        ][i % 4];
        entry(15, "pocket", "spend", units, label)?;
        if i == 19 || i == 30 {
            entry(23, "savings", "sell", 650, "Holiday fund")?;
        }
    }
    sample_statement(&conn, "savings")?;
    sample_statement(&conn, "pocket")?;
    conn.commit().map_err(sql_error)
}

/// All samples use thousand-sat steps and whole thousands of EUR per BTC.
/// Their product is the exact number of euro cents.
fn sample_entry(
    conn: &Connection,
    wallet: &str,
    when: &str,
    kind: &str,
    units: i64,
    price: i64,
    description: &str,
) -> Result<String, AppError> {
    let rate = price * 1000;
    let id = format!("demo-{wallet}-{when}");
    let direction = if matches!(kind, "buy" | "customer_payment" | "deposit") {
        "inbound"
    } else {
        "outbound"
    };
    let cents = units * price;
    let value = format!("{}.{:02}", cents / 100, cents % 100);
    conn.execute(
        "INSERT INTO transactions(id, workspace_id, profile_id, wallet_id, fingerprint,
         occurred_at, confirmed_at, direction, asset, amount, kind, description, fiat_currency,
         fiat_rate, fiat_rate_exact, fiat_value, fiat_value_exact, fiat_price_source,
         pricing_source_kind, pricing_provider, pricing_pair, pricing_timestamp, pricing_quality, created_at)
         SELECT ?1,workspace_id,profile_id,id,?1,?3,?3,?4,'BTC',?5,?6,?7,'EUR',
                ?8,?9,?10,?10,'import','manual','regtest-demo-synthetic','BTC-EUR',?3,'exact',?3
         FROM wallets WHERE id=?2",
        params![id,wallet,when,direction,units * 1_000_000,kind,description,rate,rate.to_string(),value],
    ).map_err(sql_error)?;
    Ok(id)
}

/// A last-synced date alone would leave the file wallets with no coverage range.
fn sample_statement(conn: &Connection, wallet: &str) -> Result<(), AppError> {
    conn.execute(
        "INSERT INTO import_batches(id, workspace_id, profile_id, wallet_id, source_format,
             imported_at, rows_inserted, first_row_at, last_row_at, rows_read)
         SELECT 'sample-'||w.id,w.workspace_id,w.profile_id,w.id,json_extract(w.config_json,'$.source_format'),
             json_extract(w.config_json,'$.last_synced_at'),count(*),min(t.occurred_at),max(t.occurred_at),count(*)
         FROM wallets w JOIN transactions t ON t.wallet_id=w.id
         WHERE w.id=?1 GROUP BY w.id",
        [wallet],
    ).map_err(sql_error)?;
    conn.execute(
        "INSERT INTO import_batch_transactions(batch_id,transaction_id)
         SELECT 'sample-'||wallet_id,id FROM transactions WHERE wallet_id=?1",
        [wallet],
    )
    .map_err(sql_error)?;
    Ok(())
}

/// Fixed watch-only public points derived by hashing demo labels to the curve.
/// The reserve starts empty, with no fabricated on-chain transaction.
const RESERVE: &str = concat!(
    "wsh(sortedmulti(2,",
    "025387d59cc4d1969b76d38dc951f7895ad1f20ed9680aaa5d8cb287a525a24400,",
    "029cd029257a18ca5ea753c4d93a97183c1d1f6f1f929cb9cb8683df8aa2bd88f7,",
    "0243ffc7dd7bbb181af333abbeb0bf7939fd4b51c1f0c6347cf32295b1a9a49e5c))"
);

fn business_wallets(conn: &Connection, scope: &Scope<'_>) -> Result<(), AppError> {
    // The backend names define the source types and store membership. Neither
    // name points to a configured backend in this disposable book.
    for (id, label, kind, mut input) in [
        (
            "demo-lnd",
            "Online shop · LND",
            "lnd",
            json!({
                "backend":"lnd.roastery.example",
                "btcpay_lightning":[{"backend":"pay.roastery.example","store_id":"shop","payment_method_id":"BTC-LN"}]
            }),
        ),
        (
            "demo-bark",
            "Café Wien · Bark (Ark)",
            "custom",
            setup::wallet_source_config(
                "pay.roastery.example",
                "cafe",
                "BTC-ARK",
                None,
                Some("regtest"),
            ),
        ),
        (
            "demo-reserve",
            "Multisig reserve (2 of 3)",
            "descriptor",
            json!({"descriptor":RESERVE}),
        ),
        (
            "demo-bitstamp",
            "Bitstamp",
            "bitstamp",
            json!({"source_format":"bitstamp_csv"}),
        ),
        (
            "demo-bitvavo",
            "Bitvavo",
            "bitvavo",
            json!({"source_format":"bitvavo_csv"}),
        ),
    ] {
        input["chain"] = json!("bitcoin");
        input["network"] = json!("regtest");
        input["last_synced_at"] = json!("2026-12-02T19:30:00Z");
        let config = config::validate(kind, &input)?;
        conn.execute(
            "INSERT INTO accounts(id,workspace_id,profile_id,code,label,account_type,asset,created_at)
             VALUES(?1,?2,?3,?1,?4,'asset','BTC','2026-11-15T00:00:00Z')",
            params![id,scope.workspace_id,scope.profile_id,label],
        ).map_err(sql_error)?;
        conn.execute(
            "INSERT INTO wallets(id,workspace_id,profile_id,account_id,label,kind,config_json,created_at)
             VALUES(?1,?2,?3,?1,?4,?5,?6,'2026-11-15T00:00:00Z')",
            params![id,scope.workspace_id,scope.profile_id,label,kind,config::stored_json(&config)],
        ).map_err(sql_error)?;
    }
    // Later than the bundled receipts. None of the invoices below is booked again.
    for (day, wallet, kind, units, label) in [
        (16, "demo-bitstamp", "buy", 500, "Treasury purchase"),
        (17, "demo-bitvavo", "buy", 250, "Weekly savings plan"),
        (
            18,
            "demo-lnd",
            "customer_payment",
            45,
            "Coffee subscription",
        ),
        (19, "demo-bark", "customer_payment", 6, "Cappuccino"),
        (23, "demo-bitstamp", "buy", 350, "Treasury purchase"),
        (24, "demo-bitvavo", "buy", 250, "Weekly savings plan"),
        (25, "demo-lnd", "customer_payment", 32, "Espresso beans"),
        (26, "demo-bark", "customer_payment", 12, "Coffee and cake"),
    ] {
        let when = format!("2026-11-{day}T11:30:00Z");
        sample_entry(conn, wallet, &when, kind, units, 78, label)?;
    }
    sample_statement(conn, "demo-bitstamp")?;
    complete_sample_return(conn, scope)?;
    sample_statement(conn, "demo-bitvavo")?;
    kassiber_wallets::invalidate_journals(conn, scope.profile_id)
}

/// The frozen chain predates the scenario's full return. Preserve its real
/// graph, amounts and fees. A separate sample statement settles the last
/// 10,000 sats. A regenerated, balanced scenario needs no extra entry.
fn complete_sample_return(conn: &Connection, scope: &Scope<'_>) -> Result<(), AppError> {
    let Some(loan) = kassiber_transactions::loans::collateral(conn, scope.profile_id)?
        .into_iter()
        .find(|c| c.loan.as_deref() == Some("regtest-loan-1") && c.asset == "BTC")
    else {
        return Ok(());
    };
    if !loan.needs_review() {
        return Ok(());
    }
    if loan.invalid
        || loan.remaining != 10_000_000
        || loan.returns != ["5c07acf8-5882-4dc5-93a2-274b634ec83f"]
    {
        return Err(AppError::new(
            "demo_payload_invalid",
            "Unexpected demo collateral return",
        ));
    }
    let when = "2023-05-10T12:00:00Z";
    let id = sample_entry(
        conn,
        "demo-bitstamp",
        when,
        "deposit",
        10,
        25,
        "Final collateral return",
    )?;
    // Keep the 2023 receipt separate from November 2026. A single batch
    // spanning both dates would imply continuous statement coverage.
    conn.execute(
        "INSERT INTO import_batches(id, workspace_id, profile_id, wallet_id, source_format,
             imported_at, rows_inserted, first_row_at, last_row_at, rows_read)
         SELECT 'sample-settlement',workspace_id,profile_id,id,'bitstamp_csv',
             json_extract(config_json,'$.last_synced_at'),1,?1,?1,1
         FROM wallets WHERE id='demo-bitstamp'",
        [when],
    )
    .map_err(sql_error)?;
    conn.execute(
        "INSERT INTO import_batch_transactions(batch_id,transaction_id)
                  VALUES('sample-settlement',?1)",
        [&id],
    )
    .map_err(sql_error)?;
    conn.execute(
        "INSERT INTO loan_legs(id,workspace_id,profile_id,transaction_id,loan_id,role,note,created_at)
         VALUES('demo-final-return',?1,?2,?3,'regtest-loan-1','collateral_release',
                'Synthetic settlement of the remaining collateral on the exchange statement.',?4)",
        params![scope.workspace_id,scope.profile_id,id,when]
    ).map_err(sql_error)?;
    Ok(())
}

/// Only the roastery fixture has these known counterparties. The recurring
/// receipts in full_accounting.json come from customers, the exchange and
/// the mining pool. Never turn custody moves, loans, dust, opening balances
/// or the intentionally incomplete case into reviewed economic origins.
fn business_origins(conn: &Connection, scope: &Scope<'_>) -> Result<(), AppError> {
    conn.execute(
        "WITH samples AS (
            SELECT t.*,
              CASE
                WHEN w.id IN ('demo-bitstamp','demo-bitvavo') AND t.kind='buy' THEN 'fiat_purchase'
                WHEN w.id IN ('demo-bark','demo-lnd') AND t.kind='customer_payment' THEN 'income'
                WHEN w.label='Mining Rig' THEN 'mining'
                WHEN w.label IN ('Merchant','Merchant 2022','Spending') THEN 'income'
                WHEN w.label='Liquid Payments' AND t.occurred_at > '2018-11-20T10:50:00Z' THEN 'income'
                WHEN w.label='Cold Storage' AND t.amount=6482105000 THEN 'exchange_withdrawal'
                WHEN w.label='Cold Storage 2024' AND t.amount=3145729000 THEN 'exchange_withdrawal'
                WHEN w.label IN ('Treasury','Treasury 2020') THEN 'exchange_withdrawal'
              END AS origin
            FROM transactions t JOIN wallets w ON w.id=t.wallet_id
            WHERE t.profile_id=?1 AND t.direction='inbound' AND t.excluded=0 AND t.confirmed_at IS NOT NULL
              AND t.occurred_at > '2017-09-01T09:30:00Z' AND t.amount>0
              -- Unsolicited dust and the Liquid peg-out are not sales or exchange withdrawals.
              AND NOT (w.label='Merchant' AND t.amount=600000)
              AND NOT (w.label='Treasury 2020' AND t.amount=4080000000)
              AND t.privacy_boundary IS NULL
              AND NOT EXISTS (SELECT 1 FROM loan_legs l WHERE l.transaction_id=t.id)
              AND NOT EXISTS (SELECT 1 FROM source_funds_links l WHERE l.to_transaction_id=t.id)
              AND NOT EXISTS (SELECT 1 FROM journal_custody_decisions d WHERE d.target_transaction_id=t.id)
              AND (t.wallet_id IN ('demo-bitstamp','demo-bitvavo','demo-lnd','demo-bark')
                   OR EXISTS (SELECT 1 FROM journal_entries j WHERE j.transaction_id=t.id
                       AND j.entry_type='acquisition' AND j.quantity=t.amount))
         )
         INSERT INTO source_funds_sources(id,workspace_id,profile_id,source_type,label,asset,amount,
             acquired_at,description,created_at,updated_at)
         SELECT 'demo-origin-'||id,workspace_id,profile_id,origin,
           'Demo · '||CASE WHEN kind IN ('buy','customer_payment') THEN description
             WHEN origin='income' THEN 'Customer payment' WHEN origin='mining' THEN 'Pool payout'
             ELSE 'Exchange withdrawal' END,
           asset,amount,occurred_at,'Synthetic roastery sample',created_at,created_at
         FROM samples WHERE origin IS NOT NULL", [scope.profile_id]
    ).map_err(sql_error)?;
    conn.execute(
        "INSERT INTO source_funds_links(id,workspace_id,profile_id,from_source_id,to_transaction_id,
          link_type,state,confidence,method,asset,allocation_amount,from_asset,allocation_policy,
          explanation,created_at,updated_at)
         SELECT 'demo-link-'||t.id,t.workspace_id,t.profile_id,s.id,t.id,'manual_source','reviewed',
          'strong','synthetic_fixture_review',t.asset,t.amount,t.asset,'explicit',
          s.description,s.created_at,s.updated_at
         FROM transactions t JOIN source_funds_sources s ON s.id='demo-origin-'||t.id AND s.profile_id=t.profile_id
         WHERE t.profile_id=?1", [scope.profile_id]
    ).map_err(sql_error)?;
    // Allocate just the November payroll principal. The migration pooled
    // many inputs. This is a sample accounting decision, not a tracing
    // claim about individual sats. The 2026 transfer spends change from
    // the collateral lock, not the pledged output.
    let path = [
        "cc0c39db-7067-46a7-8b82-8fd560477dc1", // 2021 exchange withdrawal
        "1ae45b63-fcde-48f3-bbdb-447268bcf943", // cold storage migration
        "de5372a8-8c26-47cf-829c-75f44b3a006c", // Cold Storage 2024
        "c05ca625-2c5e-4f21-b12c-2ba58975d702", // October transfer
        "b6a6b8d5-b273-46eb-b7a1-a75a1049ef56", // Treasury 2020
        "4f743a3b-9045-473b-afd8-d838b64bcbb4", // LA-2026-0011
    ];
    for pair in path.windows(2) {
        let inserted = conn.execute(
            "INSERT INTO source_funds_links(id,workspace_id,profile_id,from_transaction_id,to_transaction_id,
                link_type,state,confidence,method,asset,allocation_amount,from_asset,from_allocation_amount,
                allocation_policy,explanation,created_at,updated_at)
             SELECT 'demo-flow-'||b.id,b.workspace_id,b.profile_id,a.id,b.id,'self_transfer','reviewed',
                'strong','synthetic_fixture_review','BTC',p.amount,'BTC',p.amount,'explicit',
                'Synthetic treasury allocation for November payroll (LA-2026-0011)',p.created_at,p.created_at
             FROM transactions a JOIN transactions b ON a.profile_id=b.profile_id
             JOIN transactions p ON p.profile_id=b.profile_id
             WHERE a.id=?1 AND b.id=?2 AND p.id=?3 AND b.profile_id=?4
               AND a.asset='BTC' AND b.asset='BTC' AND p.amount=1028460000
               AND a.amount>=p.amount AND b.amount>=p.amount AND a.occurred_at<=b.occurred_at
               AND (a.wallet_id=b.wallet_id OR a.external_id=b.external_id)",
            params![pair[0],pair[1],path[5],scope.profile_id]
        ).map_err(sql_error)?;
        if inserted != 1 {
            return Err(AppError::new(
                "demo_payload_invalid",
                "Unexpected demo payroll path",
            ));
        }
    }
    Ok(())
}

/// Enrich the bundled roastery through the same provenance writer as Greenfield.
pub(super) fn business(database: &Path) -> Result<(), AppError> {
    let db = Connection::open(database).map_err(sql_error)?;
    let conn = write_transaction(&db).map_err(sql_error)?;
    let (workspace, profile): (String, String) = conn.query_row(
        "SELECT workspace_id,id FROM profiles WHERE id=(SELECT value FROM settings WHERE key='context_profile')",
        [], |r| Ok((r.get(0)?,r.get(1)?)),
    ).map_err(sql_error)?;
    let scope = Scope {
        workspace_id: &workspace,
        profile_id: &profile,
    };
    business_wallets(&conn, &scope)?;
    business_origins(&conn, &scope)?;
    // Two storefronts share one receiving wallet. Alternate their receipts
    // so the same payment is never attributed to both stores.
    for (server, store, label, wallet, method, parity) in [
        (
            "pay.roastery.example",
            "cafe",
            "Café Wien",
            "Merchant 2022",
            "BTC-CHAIN",
            0,
        ),
        (
            "pay.roastery.example",
            "shop",
            "Online shop",
            "Merchant 2022",
            "BTC-CHAIN",
            1,
        ),
        (
            "events.roastery.example",
            "tickets",
            "Tasting tickets",
            "Merchant",
            "BTC-CHAIN",
            0,
        ),
        (
            "pay.roastery.example",
            "wholesale",
            "Wholesale",
            "Liquid Payments",
            "LBTC-CHAIN",
            0,
        ),
    ] {
        let changed = conn.execute(
            "UPDATE wallets SET config_json=json_insert(
              json_insert(config_json,'$.btcpay_provenance',json_array()),
              '$.btcpay_provenance[#]',json_object('backend',?1,'store_id',?2,'store_name',?3,'payment_method_id',?4))
              WHERE profile_id=?5 AND label=?6",
            params![server,store,label,method,profile,wallet],
        ).map_err(sql_error)?;
        if changed != 1 {
            return Err(AppError::new(
                "demo_payload_invalid",
                "Demo settlement wallet missing",
            ));
        }
        let mut stmt = conn.prepare(
            "SELECT t.external_id, t.occurred_at, t.amount, t.fiat_value_exact, t.fiat_rate_exact
             FROM transactions t JOIN wallets w ON w.id=t.wallet_id
             WHERE w.profile_id=?1 AND w.label=?2 AND t.external_id_kind='txid'
             AND t.direction='inbound' AND t.confirmed_at IS NOT NULL AND t.excluded=0
             AND t.fiat_value_exact IS NOT NULL AND t.fiat_rate_exact IS NOT NULL
             ORDER BY t.occurred_at DESC,t.id LIMIT 24"
        ).map_err(sql_error)?;
        let rows = stmt
            .query_map(params![profile, wallet], |r| {
                Ok((
                    r.get::<_, String>(0)?,
                    r.get::<_, String>(1)?,
                    r.get::<_, i64>(2)?,
                    r.get::<_, String>(3)?,
                    r.get::<_, String>(4)?,
                ))
            })
            .map_err(sql_error)?;
        let mut invoices = Vec::new();
        for (index, row) in rows.enumerate() {
            let (txid, when, msat, fiat, rate) = row.map_err(sql_error)?;
            if wallet == "Merchant 2022" && index % 2 != parity {
                continue;
            }
            let btc = format!("{}.{:011}", msat / 100_000_000_000, msat % 100_000_000_000);
            let payment = dict([
                ("txid", s(txid)),
                ("amount", s(btc)),
                ("rate", s(rate)),
                ("payment_method_id", s(method)),
                ("status", s("Settled")),
            ]);
            invoices.push(dict([
                ("store_id", s(store)),
                ("invoice_id", s(format!("demo-{store}-{index}"))),
                ("order_id", s(format!("{store}-{}", 1200 - index))),
                ("amount", s(fiat)),
                ("currency", s("EUR")),
                ("created_at", s(when)),
                ("status", s("Settled")),
                ("origin_label", s(label)),
                ("payments", Value::List(vec![payment])),
            ]));
        }
        btcpay_records::upsert_provenance(&conn, &scope, server, &invoices)?;
        if store == "cafe" {
            btcpay_records::upsert_account_route(
                &conn,
                &scope,
                server,
                store,
                "BTC-LN",
                Some(label),
            )?;
        }
        // This is a fixed sample snapshot, not a live sync at demo startup.
        conn.execute(
            "INSERT INTO btcpay_store_sync_states(profile_id,backend_name,store_id,last_attempt_at,
             last_success_at,invoices_seen,payouts_seen,updated_at)
             VALUES(?1,?2,?3,?4,?4,?5,0,?4)",
            params![
                profile,
                server,
                store,
                "2026-12-02T19:30:00Z",
                invoices.len() as i64
            ],
        )
        .map_err(sql_error)?;
    }
    conn.commit().map_err(sql_error)
}
