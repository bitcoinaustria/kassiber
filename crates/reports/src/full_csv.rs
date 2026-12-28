//! The full report's stored inputs (holdings, gains, history and summary)
//! and its CSV bundle.
use super::*;
use artifact_csv::{list, File, Prepared};

fn number(row: &Value, key: &str) -> f64 {
    py_str(value(row, key)).parse().unwrap_or(0.0)
}
pub(super) fn aggregate(portfolio: &[Value]) -> Result<Vec<Value>> {
    aggregate_balances(portfolio, false)
}

fn aggregate_balances(portfolio: &[Value], exact: bool) -> Result<Vec<Value>> {
    let mut grouped: Vec<Value> = Vec::new();
    for row in portfolio {
        let index = grouped.iter().position(|r| {
            value(r, "account") == value(row, "account") && value(r, "asset") == value(row, "asset")
        });
        let index = index.unwrap_or_else(|| {
            grouped.push(dict([
                ("account", value(row, "account").clone()),
                ("asset", value(row, "asset").clone()),
            ]));
            grouped.len() - 1
        });
        for key in ["quantity", "cost_basis", "market_value", "unrealized_pnl"] {
            // A holding without a value in the book leaves its bucket's
            // value unknown (`null`), never understated.
            let known = |row: &Value| !matches!(get(row, key), Some(Value::Null));
            let sum = if known(&grouped[index]) && known(row) {
                if exact {
                    let previous = decimal(value(&grouped[index], key))?;
                    s(add(&previous, &decimal(value(row, key))?)?.to_string())
                } else {
                    Value::Float(number(&grouped[index], key) + number(row, key))
                }
            } else {
                Value::Null
            };
            replace(&mut grouped[index], key, sum);
        }
    }
    grouped.sort_by_key(|row| {
        (
            artifact_csv::cell(value(row, "account")),
            artifact_csv::cell(value(row, "asset")),
        )
    });
    for row in &mut grouped {
        // Legacy exports round-trip the summed float through Decimal(str()).
        let msat = decimal(value(row, "quantity"))?
            .mul(&Decimal::from(100_000_000_000_i64), &DECIMAL)
            .map_err(arithmetic)?;
        let msat = kassiber_pytext::parse_int(
            &msat
                .to_fixed_places(0, Rounding::HalfUp)
                .map_err(arithmetic)?,
        )
        .map_err(|_| AppError::new("internal_error", "invalid report quantity"))?;
        let n: f64 = msat
            .to_string()
            .parse()
            .map_err(|_| AppError::new("internal_error", "invalid report quantity"))?;
        replace(row, "quantity_sat", Value::Float(n / 1000.0));
        replace(row, "quantity_msat", Value::Int(msat));
    }
    Ok(grouped)
}

pub(super) fn inventory(
    conn: &Connection,
    profile: &str,
    wallet: Option<&str>,
) -> Result<Vec<Value>> {
    Ok(listed(conn, profile, wallet)?
        .into_iter()
        .map(|(_, row)| row)
        .collect())
}

/// `list_wallets` with each row's id, validating every wallet's configuration
/// before a scope applies, as Python does.
pub(super) fn listed(
    conn: &Connection,
    profile: &str,
    wallet: Option<&str>,
) -> Result<Vec<(String, Value)>> {
    let mut result = Vec::new();
    for row in rows(
        conn,
        "SELECT id,label,kind,config_json FROM wallets WHERE profile_id=? ORDER BY label",
        [profile],
    )? {
        let raw = value(&row, "config_json");
        let raw = if truthy(raw) {
            py_str(raw)
        } else {
            "{}".into()
        };
        let config = kassiber_pytext::loads(&raw)
            .map_err(|e| AppError::new("internal_error", e.to_string()))?;
        if !matches!(config, Value::Dict(_)) {
            let message = if matches!(config, Value::List(_)) {
                "pop expected at most 1 argument, got 2".into()
            } else {
                format!(
                    "'{}' object has no attribute 'pop'",
                    kassiber_envelope::type_name(&config)
                )
            };
            return Err(AppError::new("internal_error", message));
        }
        let mut chain = String::new();
        let mut network = String::new();
        let mut descriptor = false;
        if [
            "descriptor",
            "change_descriptor",
            "xpub",
            "addresses",
            "sp_descriptor",
            "chain",
            "network",
        ]
        .iter()
        .any(|key| truthy(value(&config, key)))
        {
            chain = kassiber_wallets::descriptors::normalize_chain(&artifact_csv::cell(value(
                &config, "chain",
            )))
            .map_err(descriptor_error)?;
            network = kassiber_wallets::descriptors::normalize_network(
                &chain,
                &artifact_csv::cell(value(&config, "network")),
            )
            .map_err(descriptor_error)?;
        }
        if truthy(value(&config, "descriptor")) || truthy(value(&config, "xpub")) {
            let selected = dict(
                [
                    "descriptor",
                    "change_descriptor",
                    "xpub",
                    "script_types",
                    "synthesize_change",
                    "descriptor_source",
                    "chain",
                    "network",
                    "gap_limit",
                ]
                .into_iter()
                .filter_map(|k| get(&config, k).map(|v| (k, v.clone()))),
            );
            let encoded = kassiber_pyjson::dumps(&selected, &Default::default())
                .map_err(|e| AppError::new("internal_error", e.to_string()))?;
            let loaded = serde_json::from_str(&encoded)
                .ok()
                .map(|config| kassiber_wallets::descriptors::load(&config));
            match loaded {
                Some(Ok(Some(plan))) => {
                    chain = plan.chain;
                    network = plan.network;
                    descriptor = true;
                }
                Some(Ok(None)) => (),
                Some(Err(kassiber_wallets::descriptors::Error::App(error)))
                    if error.code != "dependency_missing" =>
                {
                    return Err(error)
                }
                _ => descriptor = true,
            }
        }
        // Python lists/validates every wallet before applying report scope.
        if wallet.is_some_and(|id| text(&row, "id") != id) {
            continue;
        }
        result.push((
            text(&row, "id"),
            dict([
                ("wallet", value(&row, "label").clone()),
                ("kind", value(&row, "kind").clone()),
                ("chain", s(chain)),
                ("network", s(network)),
                (
                    "backend",
                    get(&config, "backend").cloned().unwrap_or_else(|| s("")),
                ),
                (
                    "gap_limit",
                    get(&config, "gap_limit").cloned().unwrap_or_else(|| {
                        if descriptor {
                            Value::Int(100.into())
                        } else {
                            s("")
                        }
                    }),
                ),
            ]),
        ));
    }
    Ok(result)
}

fn descriptor_error(error: kassiber_wallets::descriptors::Error) -> AppError {
    match error {
        kassiber_wallets::descriptors::Error::Value(message) => {
            AppError::new("internal_error", message)
        }
        kassiber_wallets::descriptors::Error::App(error) => error,
    }
}

/// The full report's CSV bundle: the shared design's tables over the full
/// report's model, one CSV per table and `manifest.json`, in one ZIP.
pub(super) fn prepare(
    conn: &Connection,
    workspace: &Value,
    profile: &Value,
    args: &Value,
    sources: &dyn kassiber_setup::Sources,
) -> Result<Prepared> {
    let draft = draft_mode(args);
    let reasons = if draft {
        require_context_admit(conn, profile, false, true)?
    } else {
        Vec::new()
    };
    let model = full_pdf::model(conn, workspace, profile, args, sources)?;
    let mut design = report_design::full(&model);
    if privacy_mode(args) {
        design.apply_privacy_mode_for(&wealth::wallet_custody_map(conn, &text(profile, "id"))?);
    }
    if draft {
        design.apply_draft(&reasons);
    }
    let tables: Vec<(&str, usize)> = design
        .sections
        .iter()
        .flat_map(|s| &s.blocks)
        .filter_map(|b| match b {
            report_design::Block::Table(t) => Some((t.id, t.rows.len())),
            _ => None,
        })
        .collect();
    let rows: usize = tables.iter().map(|(_, n)| n).sum();
    let wallet = if truthy(value(args, "wallet")) {
        Some(kassiber_wallets::resolve(
            conn,
            &text(profile, "id"),
            &text(args, "wallet"),
        )?)
    } else {
        None
    };
    let scope = match &wallet {
        Some(wallet) => wallet.label.clone(),
        None => text(profile, "label"),
    };
    Ok(Prepared {
        files: vec![File {
            name: "report.zip".into(),
            sheet: String::new(),
            bytes: report_design::csv_zip(&design)?,
            rows,
        }],
        metadata: dict([
            ("title", s(format!("Kassiber Report - {scope}"))),
            (
                "wallet",
                if truthy(value(args, "wallet")) {
                    value(args, "wallet").clone()
                } else {
                    s("")
                },
            ),
            (
                "sections",
                Value::List(tables.iter().map(|(id, _)| s(*id)).collect()),
            ),
            ("rows", Value::Int(rows.into())),
        ]),
        completion: (!draft).then(|| crate::export_completion::Completion {
            kind: "full-report.csv".into(),
            year: None,
            end_year: None,
            scope: match &wallet {
                Some(wallet) => dict([("wallet_ids", Value::List(vec![s(wallet.id.as_str())]))]),
                None => Value::Null,
            },
        }),
    })
}

/// The full report's stored inputs, read in Python's order so the first
/// failing read is the one Python reports. Shared by the CSV, XLSX and PDF.
pub(super) struct Context {
    pub wallet: Option<kassiber_wallets::Wallet>,
    pub inventory: Vec<Value>,
    pub summary: Value,
    pub portfolio: Vec<Value>,
    pub capital: Vec<Value>,
    pub balances: Vec<Value>,
    pub generated_at: String,
    pub history: Vec<Value>,
}

pub(super) fn context(
    conn: &Connection,
    workspace: &Value,
    profile: &Value,
    args: &Value,
    sources: &dyn kassiber_setup::Sources,
    wallet_basis: Option<&ProofBasis>,
) -> Result<Context> {
    let id = text(profile, "id");
    let wallet = if truthy(value(args, "wallet")) {
        Some(kassiber_wallets::resolve(conn, &id, &text(args, "wallet"))?)
    } else {
        None
    };
    let wallet_id = wallet.as_ref().map(|w| w.id.as_str());
    let inventory = inventory(conn, &id, wallet_id)?;
    let summary = summary::report(conn, workspace, profile, args)?;
    // The guest sums decimal amounts before display rounding. Keep the
    // decimal through holdings, capital rows and chart history.
    let proof_pdf = wallet_basis.is_some();
    let mut portfolio = list(&holdings::report_amounts(
        conn,
        profile,
        true,
        false,
        wallet_basis,
    )?)
    .to_vec();
    let mut capital = capital_gains_with(conn, profile, proof_pdf)?;
    if let Some(wallet) = &wallet {
        portfolio.retain(|r| text(r, "wallet") == wallet.label);
        capital.retain(|r| text(r, "wallet") == wallet.label);
    }
    let balances = if proof_pdf {
        aggregate_balances(&portfolio, true)?
    } else {
        aggregate(&portfolio)?
    };
    let generated_at = sources.now(conn)?;
    let mut history = history::build(
        conn,
        profile,
        &dict([
            ("wallet", wallet_id.map(s).unwrap_or(Value::Null)),
            ("end", s(generated_at.as_str())),
        ]),
        None,
        None,
        proof_pdf,
    )?;
    if let Value::Int(limit) = value(args, "history_limit") {
        if limit > &0.into() {
            history.drain(
                ..history
                    .len()
                    .saturating_sub(usize::try_from(limit.clone()).unwrap_or(usize::MAX)),
            );
        }
    }
    Ok(Context {
        wallet,
        inventory,
        summary,
        portfolio,
        capital,
        balances,
        generated_at,
        history,
    })
}

#[cfg(test)]
mod aggregate_tests {
    use super::*;

    #[test]
    fn proof_basis_and_monthly_quotes_keep_the_last_decimal_after_a_partial_sale() {
        let conn = crate::same_time_rate_book();
        conn.execute_batch(
            "UPDATE transactions SET fiat_rate=2.675,fiat_rate_exact='2.67499999999999999';
             INSERT INTO journal_entries(id,workspace_id,profile_id,transaction_id,wallet_id,
                occurred_at,entry_type,asset,quantity,fiat_value,fiat_value_exact,cost_basis,cost_basis_exact,created_at) VALUES
             ('a','ws','p','x','w','2024-06-01T00:00:00Z','acquisition','BTC',200000000000,5.35,'5.34999999999999998',NULL,NULL,'t'),
             ('b','ws','p','y','w','2024-06-02T00:00:00Z','disposal','BTC',-100000000000,0,NULL,2.675,'2.67499999999999999','t');
             INSERT INTO journal_wallet_holdings(id,workspace_id,profile_id,wallet_id,wallet_label,account_code,asset,quantity,cost_basis,created_at)
             VALUES ('h','ws','p','w','Cold','treasury','BTC',100000000000,2.675,'t');",
        ).unwrap();
        let profile = rows(&conn, "SELECT * FROM profiles", []).unwrap().remove(0);
        let end = "2024-06-30T00:00:00Z";
        let args = dict([("end", s(end))]);
        let exact: Decimal = "2.67499999999999999".parse().unwrap();
        let display = history::proof_display(&conn, &profile, end, false).unwrap();
        assert_eq!(display.months["2024-06"]["BTC"].0, exact);
        let proof = history::build(&conn, &profile, &args, None, None, true).unwrap();
        let plain = history::report(&conn, &profile, &args).unwrap();
        for key in ["cumulative_cost_basis", "market_value"] {
            assert_eq!(decimal(value(&proof[0], key)).unwrap(), exact);
            assert_eq!(value(&plain[0], key), &Value::Float(2.675));
        }
        let portfolio = |basis: Option<&ProofBasis>| {
            holdings::report_amounts(&conn, &profile, true, false, basis)
        };
        let key = ("w".to_string(), "BTC".to_string());
        let basis = ProofBasis::from([(key.clone(), exact.clone())]);
        let held = portfolio(Some(&basis)).unwrap();
        assert_eq!(
            decimal(value(&list(&held)[0], "cost_basis")).unwrap(),
            exact
        );
        assert_eq!(
            value(&list(&portfolio(None).unwrap())[0], "cost_basis"),
            &Value::Float(2.675)
        );
        for wrong in [
            ProofBasis::new(),
            ProofBasis::from([(key, Decimal::zero())]),
        ] {
            assert_eq!(portfolio(Some(&wrong)).unwrap_err().code, "proof_stale");
        }
    }

    #[test]
    fn proof_capital_prefers_exact_fiat_and_falls_back_only_when_absent() {
        let conn = crate::same_time_rate_book();
        conn.execute_batch(
            "INSERT INTO settings(key,value) VALUES('database_instance_id','0123456789abcdef0123456789abcdef');
             INSERT INTO journal_entries(id,workspace_id,profile_id,transaction_id,wallet_id,
                 occurred_at,entry_type,asset,quantity,proceeds,cost_basis,gain_loss,
                 proceeds_exact,cost_basis_exact,gain_loss_exact,created_at)
             SELECT id,workspace_id,profile_id,id,wallet_id,occurred_at,'disposal',asset,-amount,
                 2.675,4.125,-1.45,'2.67499999999999999','4.12500000000000001','-1.45000000000000002',
                 created_at FROM transactions WHERE id='x';",
        )
        .unwrap();
        let profile = rows(&conn, "SELECT * FROM profiles", []).unwrap().remove(0);
        let amounts = |proof_pdf| {
            let rows = capital_gains_with(&conn, &profile, proof_pdf).unwrap();
            ["proceeds", "cost_basis", "gain_loss"].map(|key| value(&rows[0], key).clone())
        };
        assert_eq!(
            amounts(true),
            [
                s("2.67499999999999999"),
                s("4.12500000000000001"),
                s("-1.45000000000000002")
            ]
        );
        let legacy = [2.675, 4.125, -1.45].map(Value::Float);
        assert_eq!(amounts(false), legacy);
        conn.execute_batch(
            "UPDATE journal_entries SET proceeds_exact='',cost_basis_exact=NULL,gain_loss_exact=NULL",
        )
        .unwrap();
        assert_eq!(amounts(true), [s("2.675"), s("4.125"), s("-1.45")]);
        conn.execute_batch("UPDATE journal_entries SET proceeds_exact='invalid'")
            .unwrap();
        assert!(capital_gains_with(&conn, &profile, true).is_err());
        assert_eq!(amounts(false), legacy);
    }

    #[test]
    fn proof_capital_keeps_the_smallest_unit_and_plain_exports_keep_floats() {
        let conn = crate::same_time_rate_book();
        conn.execute_batch(
            "INSERT INTO settings(key,value) VALUES('database_instance_id','0123456789abcdef0123456789abcdef');
             UPDATE transactions SET asset='ETH',amount=100000000000000001 WHERE id='x';
             INSERT INTO journal_entries(id,workspace_id,profile_id,transaction_id,wallet_id,
                 occurred_at,entry_type,asset,quantity,proceeds,created_at)
             SELECT id,workspace_id,profile_id,id,wallet_id,occurred_at,'income',asset,amount,
                 1000000,created_at FROM transactions WHERE id='x';",
        )
        .unwrap();
        let profile = rows(&conn, "SELECT * FROM profiles", []).unwrap().remove(0);
        let basis = ProofBasis::new();
        let quantity = |proof_pdf: bool| {
            let report = context(
                &conn,
                &dict([("id", s("ws"))]),
                &profile,
                &Value::Null,
                &kassiber_setup::SystemSources,
                proof_pdf.then_some(&basis),
            )
            .unwrap();
            value(&report.capital[0], "quantity").clone()
        };
        assert_eq!(quantity(true), s("1000000.00000000001"));
        assert_eq!(quantity(false), Value::Float(1_000_000.0));
    }

    fn row(wallet: &str, asset: &str, quantity: f64, market: Value) -> Value {
        dict([
            ("wallet", s(wallet)),
            ("account", s("treasury")),
            ("asset", s(asset)),
            ("quantity", Value::Float(quantity)),
            ("cost_basis", Value::Float(100.0)),
            ("market_value", market.clone()),
            ("unrealized_pnl", market),
        ])
    }

    /// The balances bucket of one account and asset sums every wallet's
    /// row; a row without a value in the book leaves that value unknown.
    #[test]
    fn aggregate_sums_each_bucket_and_keeps_unknown_values_unknown() {
        let balances = aggregate(&[
            row("A", "BTC", 0.25, Value::Float(10_000.0)),
            row("B", "BTC", 0.5, Value::Float(20_000.0)),
            row("A", "ETH", 1.0, Value::Float(3_000.0)),
            row("B", "ETH", 2.0, Value::Null),
        ])
        .unwrap();
        let bucket = |asset: &str| {
            balances
                .iter()
                .find(|row| text(row, "asset") == asset)
                .unwrap()
                .clone()
        };
        let btc = bucket("BTC");
        assert_eq!(value(&btc, "quantity"), &Value::Float(0.75));
        assert_eq!(
            value(&btc, "quantity_msat"),
            &Value::Int(75_000_000_000i64.into())
        );
        assert_eq!(value(&btc, "cost_basis"), &Value::Float(200.0));
        assert_eq!(value(&btc, "market_value"), &Value::Float(30_000.0));
        let eth = bucket("ETH");
        assert_eq!(value(&eth, "quantity"), &Value::Float(3.0));
        assert_eq!(value(&eth, "market_value"), &Value::Null);
        assert_eq!(value(&eth, "unrealized_pnl"), &Value::Null);
    }
}
