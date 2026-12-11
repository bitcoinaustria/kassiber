//! Local sample inputs. No sync backend, live credential or remote lookup.
use super::{sql_error, AppError, Connection, Path};
use kassiber_envelope::{dict, s};
use kassiber_pyjson::Value;
use kassiber_store::{rusqlite::params, write_transaction};
use kassiber_transactions::{btcpay_records, Scope};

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
        let rate = i64::from(price) * 1000;
        conn.execute(
            "INSERT INTO rates_cache(pair,timestamp,rate,rate_exact,source,fetched_at,granularity,method)
             VALUES('BTC-EUR',?1,?2,?3,'regtest-demo-synthetic',?1,'monthly','sample')",
            params![date,rate,rate.to_string()],
        ).map_err(sql_error)?;
        let entry = |day: u8, wallet: &str, kind: &str, units: i64, description: &str| {
            let when = format!("{month}-{day:02}T11:30:00Z");
            let id = format!("demo-{wallet}-{when}");
            let direction = if kind == "buy" { "inbound" } else { "outbound" };
            let cents = units * i64::from(price);
            let value = format!("{}.{:02}", cents / 100, cents % 100);
            conn.execute(
                "INSERT INTO transactions(id, workspace_id, profile_id, wallet_id, fingerprint,
                 occurred_at, confirmed_at, direction, asset, amount, kind, description, fiat_currency,
                 fiat_rate, fiat_rate_exact, fiat_value, fiat_value_exact, fiat_price_source,
                 pricing_source_kind, pricing_provider, pricing_pair, pricing_timestamp, pricing_quality, created_at)
                 VALUES(?1,'private-demo','personal',?2,?1,?3,?3,?4,'BTC',?5,?6,?7,'EUR',
                        ?8,?9,?10,?10,'import','manual','regtest-demo-synthetic','BTC-EUR',?3,'exact',?3)",
                params![id,wallet,when,direction,units * 1_000_000, kind, description,rate,rate.to_string(),value],
            ).map_err(sql_error)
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
    // Coverage comes from the actual rows of each sample statement. A
    // last-synced date alone would leave the file wallets with no range.
    conn.execute_batch(
        "INSERT INTO import_batches(id, workspace_id, profile_id, wallet_id, source_format,
             imported_at, rows_inserted, first_row_at, last_row_at, rows_read)
         SELECT 'sample-'||wallet_id,workspace_id,profile_id,wallet_id,'custom_csv',
             '2026-11-30T12:00:00Z',count(*),min(occurred_at),max(occurred_at),count(*)
         FROM transactions WHERE profile_id='personal' GROUP BY workspace_id,profile_id,wallet_id;
         INSERT INTO import_batch_transactions(batch_id,transaction_id)
         SELECT 'sample-'||wallet_id,id FROM transactions WHERE profile_id='personal';",
    )
    .map_err(sql_error)?;
    conn.commit().map_err(sql_error)
}

/// Enrich the bundled roastery with offline records through the same
/// provenance writer as Greenfield. Existing wallet transactions, ownership
/// reviews and journal inputs stay as shipped.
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
