//! Current, transaction-backed evidence. Only a journalled acquisition can
//! end an automatic route. No synthetic source is written to the book.
mod merchant;
use super::source_funds_projection::integer;
use super::*;
use kassiber_custody::{
    codec::to_json,
    source_funds::{self, Resolved, StructuralPair},
};
use kassiber_pyjson::BigInt;
use std::collections::{BTreeMap, HashMap, HashSet};

#[derive(Default)]
pub(super) struct History {
    pub resolved: Resolved,
    pub links: HashMap<String, Vec<Value>>,
    pub sources: HashMap<String, Value>,
    pub receipts: HashMap<String, Value>,
    pub shared_rows: HashSet<String>,
    details: HashMap<String, Value>,
}

impl History {
    pub fn pairs(
        &self,
        conn: &Connection,
        profile: &str,
        active: &[Value],
    ) -> Result<Vec<StructuralPair>> {
        let owned = rows(
            conn,
            "SELECT * FROM wallet_utxos WHERE profile_id=?",
            [profile],
        )?;
        Ok(source_funds::resolved_pairs(
            &active.iter().map(to_json).collect::<Vec<_>>(),
            &owned.iter().map(to_json).collect::<Vec<_>>(),
            &self.resolved,
        ))
    }

    fn root(&mut self, row: &Value, kind: &str, quantity: &BigInt) -> Result<()> {
        let id = text(row, "id");
        let key = format!("journal:{id}");
        let label = if kind == "btcpay_payment" {
            "BTCPay".to_owned()
        } else if kind == "fiat_purchase" {
            format!("{} purchase", text(row, "wallet_label"))
        } else {
            format!("{} receipt", text(row, "wallet_label"))
        };
        self.sources.insert(
            key.clone(),
            dict([
                ("id", s(key.as_str())),
                ("source_type", s(kind)),
                ("label", s(label)),
                ("asset", value(row, "asset").clone()),
                ("amount", Value::Int(quantity.clone())),
                ("acquired_at", value(row, "occurred_at").clone()),
                ("fiat_currency", value(row, "fiat_currency").clone()),
                (
                    "fiat_value",
                    if *quantity == integer(value(row, "amount"))? {
                        value(row, "fiat_value").clone()
                    } else {
                        Value::Null
                    },
                ),
                ("review_state", s("recorded")),
            ]),
        );
        let merchant = kind == "btcpay_payment";
        let mut link = link(
            &key,
            &id,
            quantity,
            quantity,
            if merchant {
                "btcpay_payment"
            } else {
                "journal_acquisition"
            },
        );
        replace(&mut link, "from_source_id", s(key));
        replace(&mut link, "from_transaction_id", Value::Null);
        replace(
            &mut link,
            "link_type",
            s(if merchant {
                "btcpay_payment"
            } else if kind == "fiat_purchase" {
                "exchange_transfer"
            } else {
                "manual_source"
            }),
        );
        self.links.entry(id).or_default().push(link);
        Ok(())
    }
}

fn link(from: &str, to: &str, amount: &BigInt, gross: &BigInt, method: &str) -> Value {
    dict([
        ("id", s(format!("{method}:{from}:{to}"))),
        ("from_transaction_id", s(from)),
        ("to_transaction_id", s(to)),
        ("state", s("reviewed")),
        ("confidence", s("exact")),
        ("method", s(method)),
        ("link_type", s("exchange_transfer")),
        ("allocation_policy", s("explicit")),
        ("asset", s("BTC")),
        ("from_asset", s("BTC")),
        ("allocation_amount", Value::Int(amount.clone())),
        ("from_allocation_amount", Value::Int(gross.clone())),
        (
            "explanation",
            s(if method == "btcpay_payment" {
                "A settled BTCPay invoice payment matches the acquisition in the wallet journal."
            } else if method == "btcpay_spend" {
                "The wallet history accounts for this payment and its fees from the available receipts."
            } else if method == "exchange_purchase" {
                "This withdrawal uses the purchases recorded in the same exchange account, in proportion to their amounts."
            } else {
                "The current journal records this acquisition."
            }),
        ),
    ])
}

/// Only the scripts the observer attests on current rows are available to
/// this projection. No descriptor derivation, script guessing or peer data.
fn observed_index(active: &[serde_json::Value]) -> serde_json::Value {
    let mut scripts = BTreeMap::<String, Vec<serde_json::Value>>::new();
    for row in active {
        let Some((chain, network, _, asset)) = source_funds::scope(row) else {
            continue;
        };
        if chain != "bitcoin"
            || asset != "BTC"
            || !kassiber_custody::evidence::authority(row).is_ok_and(|a| a["authoritative"] == true)
        {
            continue;
        }
        let Ok(raw) =
            serde_json::from_str::<serde_json::Value>(row["raw_json"].as_str().unwrap_or_default())
        else {
            continue;
        };
        for script in raw["observer_owned_scripts"]
            .as_array()
            .into_iter()
            .flatten()
            .filter_map(|s| s.as_str())
        {
            let item =
                serde_json::json!({"wallet_id":row["wallet_id"],"chain":chain,"network":network});
            let owners = scripts.entry(script.to_ascii_lowercase()).or_default();
            if !owners.contains(&item) {
                owners.push(item);
            }
        }
    }
    serde_json::json!({"by_script":scripts})
}

fn imported_purchase(row: &Value) -> bool {
    let kind = text(row, "wallet_kind");
    let method = text(row, "pricing_method");
    kassiber_custody::interpretation::platforms::KINDS.contains(&kind.as_str())
        && (method == format!("{kind}_csv")
            || kind == "binance"
                && matches!(
                    method.as_str(),
                    "binance_history_csv" | "binance_supplemental_csv"
                ))
        && !truthy(value(row, "kind_override"))
        && text(row, "fiat_price_source") == "import"
        && text(row, "pricing_quality") == "exact"
        && decimal(value(row, "fiat_value_exact")).is_ok_and(|amount| amount.is_positive())
        && truthy(value(row, "fiat_currency"))
}

pub(super) fn load(
    conn: &Connection,
    profile: &str,
    inputs: &source_funds_report::Inputs<'_>,
) -> Result<History> {
    let active = &inputs.active;
    let mut history = History::default();
    let shared = active.iter().any(|r| {
        truthy(value(r, "privacy_boundary"))
            || text(r, "observation_fee_attribution") == "implicit_wallet_delta"
                && !truthy(value(r, "amount"))
    });
    let receipts = kassiber_transactions::commercial::settled_receipts(conn, profile)?
        .into_iter()
        .map(|r| (text(&r, "transaction_id"), r))
        .collect::<HashMap<_, _>>();
    if receipts.is_empty() && !shared && !active.iter().any(|r| text(r, "kind") == "buy") {
        return Ok(history);
    }
    let blocked: HashSet<_> = rows(
        conn,
        "SELECT transaction_id FROM journal_quarantines WHERE profile_id=?",
        [profile],
    )?
    .iter()
    .map(|r| text(r, "transaction_id"))
    .collect();
    let entries = rows(
        conn,
        "SELECT transaction_id,entry_type,SUM(quantity) AS quantity
         FROM journal_entries WHERE profile_id=? AND asset='BTC'
           AND entry_type IN ('acquisition','income','fee','transfer_fee','disposal')
         GROUP BY transaction_id,entry_type",
        [profile],
    )?;
    let mut totals = HashMap::new();
    for row in entries {
        totals.insert(
            (text(&row, "transaction_id"), text(&row, "entry_type")),
            integer(value(&row, "quantity"))?,
        );
    }
    let quantity = |id: &str, kind: &str| {
        totals
            .get(&(id.to_owned(), kind.to_owned()))
            .cloned()
            .unwrap_or_default()
    };
    let mut withdrawals = HashSet::new();
    let mut moved = HashMap::<String, BigInt>::new();
    for row in rows(
        conn,
        "SELECT source_transaction_id,target_transaction_id,reason,
                source_end_msat-source_start_msat AS amount
         FROM journal_custody_decisions WHERE profile_id=? AND state='internal_verified'",
        [profile],
    )? {
        let id = text(&row, "source_transaction_id");
        if text(&row, "reason") == "exchange_txid_exact" {
            withdrawals.insert(id);
        } else {
            let amount = integer(value(&row, "amount"))?;
            *moved.entry(id).or_default() -= &amount;
            *moved
                .entry(text(&row, "target_transaction_id"))
                .or_default() += amount;
        }
    }
    if shared {
        let mut answers = HashMap::new();
        if kassiber_store::optional::present(conn, kassiber_store::optional::SHARED_ANSWERS)
            .map_err(|_| {
                AppError::new(
                    "internal_error",
                    "Could not check shared transaction reviews",
                )
            })?
        {
            for answer in rows(
                conn,
                "SELECT txid,classification,payment_msat,residual_msat
                 FROM shared_transaction_answers a WHERE profile_id=? AND action='answer'
                   AND revision=(SELECT MAX(revision) FROM shared_transaction_answers b
                                 WHERE b.profile_id=a.profile_id AND b.txid=a.txid)",
                [profile],
            )? {
                answers.insert(text(&answer, "txid"), answer);
            }
        }
        let raw = active.iter().map(to_json).collect::<Vec<_>>();
        let index = observed_index(&raw);
        let excluded: HashSet<_> = rows(conn,
            "SELECT t.id,t.asset,t.external_id,t.external_id_kind,t.raw_json,t.payment_hash,w.kind AS wallet_kind,CASE WHEN json_valid(w.config_json) THEN json_object('chain',json_extract(w.config_json,'$.chain'),'network',json_extract(w.config_json,'$.network')) END AS config_json FROM transactions t LEFT JOIN wallets w ON w.id=t.wallet_id WHERE t.profile_id=? AND (t.excluded IS NULL OR t.excluded<>0)", [profile])?
            .iter().flat_map(|r| kassiber_custody::interpretation::observation_ids(&to_json(r))).collect();
        let wallets = rows(conn,
            &format!("SELECT w.id,w.kind,CASE WHEN json_valid(w.config_json) THEN json_object('chain',json_extract(w.config_json,'$.chain'),'network',json_extract(w.config_json,'$.network')) END AS config_json,{} FROM wallets w WHERE w.profile_id=?",kassiber_wallets::completeness::OBSERVATION_WINDOW),
            [profile])?.iter().map(to_json).collect::<Vec<_>>();
        let rounds = kassiber_custody::onchain::shared_transactions(&raw, &index, &wallets)
            .map_err(|_| {
                AppError::new(
                    "validation",
                    "Could not verify the shared transaction history",
                )
            })?;
        for (txid, round) in rounds {
            if excluded.contains(&txid)
                || round.rows.iter().any(|&i| {
                    kassiber_custody::interpretation::observation_ids(&raw[i])
                        .any(|id| excluded.contains(&id))
                })
            {
                continue;
            }
            // A balanced graph alone cannot clear a hold. Reconcile every
            // wallet delta against the current journal before following it.
            let mut gains = Vec::new();
            let mut fee_only = false;
            let resolved = round.rows.iter().all(|&i| {
                let id = text(&active[i], "id");
                if blocked.contains(&id) {
                    return false;
                }
                let wallet_delta = BigInt::from(round.nets[&text(&active[i], "wallet_id")]);
                let acquired = quantity(&id, "acquisition");
                let fees = quantity(&id, "fee") + quantity(&id, "transfer_fee");
                let paid = quantity(&id, "disposal");
                let movement = moved.get(&id).cloned().unwrap_or_default();
                if acquired > 0.into() {
                    gains.push((i, acquired.clone()));
                }
                if round.nets.len() == 1 && fees < 0.into() && paid == 0.into() {
                    fee_only = true;
                }
                movement + acquired + fees + paid == wallet_delta
            });
            if !resolved {
                continue;
            }
            let sum = |kind: &str| {
                round
                    .rows
                    .iter()
                    .map(|&i| quantity(&text(&active[i], "id"), kind))
                    .sum::<BigInt>()
            };
            let fees = -(sum("fee") + sum("transfer_fee"));
            let disposal = -sum("disposal");
            let gain = sum("acquisition");
            let input = BigInt::from(round.own_in_msat());
            let output = BigInt::from(round.own_out_msat());
            if fees < 0.into()
                || disposal < 0.into()
                || gain < 0.into()
                || &input + &gain != &output + &fees + &disposal
            {
                continue;
            }
            let residual = if gain > 0.into() {
                if sum("income") == gain {
                    "income"
                } else {
                    "acquisition"
                }
            } else if disposal > 0.into() || fees > 0.into() {
                let Some(answer) = answers.get(&txid) else {
                    continue;
                };
                if integer(value(answer, "residual_msat"))? != &fees + &disposal {
                    continue;
                }
                match text(answer, "classification").as_str() {
                    "network_fee" if disposal == 0.into() => "network_fee",
                    "service_fee" if integer(value(answer, "payment_msat"))? == disposal => {
                        "service_fee"
                    }
                    "external_payment" if integer(value(answer, "payment_msat"))? == disposal => {
                        "external_payment"
                    }
                    // A non-sale loss remains subject to tax review.
                    _ => continue,
                }
            } else {
                "balanced"
            };
            let mut item = dict([
                ("classification", s(residual)),
                ("evidence_grade", s("proven")),
                (
                    "occurred_at",
                    value(&active[round.rows[0]], "occurred_at").clone(),
                ),
            ]);
            if residual != "balanced" {
                replace(&mut item, "classification_grade", s("owner_confirmed"));
            }
            for (name, n) in [
                ("own_in", input),
                ("own_out", output),
                ("network_fee", fees),
                ("disposal", disposal),
                ("acquisition", gain),
            ] {
                replace(&mut item, name, source_funds_projection::amount(&n)?);
                replace(&mut item, &format!("{name}_msat"), Value::Int(n));
            }
            history.details.insert(txid.clone(), item);
            for (i, n) in gains {
                let kind = if quantity(&text(&active[i], "id"), "income") == n {
                    "income"
                } else {
                    "acquisition"
                };
                history.root(&active[i], kind, &n)?;
            }
            if fee_only {
                history.resolved.fee_only.insert(txid.clone());
            }
            history
                .shared_rows
                .extend(round.rows.iter().map(|&i| text(&active[i], "id")));
            history.resolved.rounds.insert(txid, round);
        }
    }
    if !receipts.is_empty() {
        for row in active {
            let id = text(row, "id");
            let Some(receipt) = receipts.get(&id) else {
                continue;
            };
            if blocked.contains(&id)
                || history.shared_rows.contains(&id)
                || truthy(value(row, "privacy_boundary"))
                || moved.contains_key(&id)
                || quantity(&id, "acquisition") != integer(value(row, "amount"))?
                || !merchant::current_observation(row)
                || !merchant::verified_rail(conn, profile, row, receipt)?
            {
                continue;
            }
            history.root(row, "btcpay_payment", &integer(value(row, "amount"))?)?;
            history.receipts.insert(id, receipt.clone());
        }
        if !history.receipts.is_empty() {
            merchant::spends(conn, profile, inputs, &blocked, &moved, &mut history)?;
        }
    }
    // A price label can be edited. Require membership in an actual,
    // hash-identified exchange import in the same wallet and profile.
    let imports = rows(
        conn,
        "SELECT t.id,b.file_sha256 FROM import_batch_transactions i
         JOIN import_batches b ON b.id=i.batch_id
         JOIN transactions t ON t.id=i.transaction_id AND t.profile_id=b.profile_id
           AND t.wallet_id=b.wallet_id
         WHERE b.profile_id=? AND t.asset='BTC' AND t.kind='buy'
           AND b.source_format=t.pricing_method",
        [profile],
    )?;
    let imported: HashSet<_> = imports
        .iter()
        .filter(|row| {
            let hash = text(row, "file_sha256");
            hash.len() == 64 && hash.bytes().all(|b| b.is_ascii_hexdigit())
        })
        .map(|row| text(row, "id"))
        .collect();
    // A fully spent pool of imported buys is deterministic at account
    // level. Never select one of several possible purchases by date/size.
    let mut pools = BTreeMap::<String, Vec<&Value>>::new();
    let mut uncertain = HashSet::new();
    for row in active.iter().filter(|r| text(r, "asset") == "BTC") {
        let wallet = text(row, "wallet_id");
        let id = text(row, "id");
        if uncertain.contains(&wallet) {
            continue;
        }
        let pool = pools.entry(wallet.clone()).or_default();
        let amount = integer(value(row, "amount"))?;
        let clean = !blocked.contains(&id) && amount > 0.into();
        if clean
            && text(row, "direction") == "inbound"
            && text(row, "kind") == "buy"
            && text(row, "pricing_source_kind") == "exchange_execution"
            && imported.contains(&id)
            && imported_purchase(row)
            && quantity(&id, "acquisition") == amount
        {
            pool.push(row);
        } else if clean
            && withdrawals.contains(&id)
            && !pool.is_empty()
            && pool.len() <= 500
            && pool.iter().all(|buy| {
                source_funds_report::timestamp_after(
                    value(row, "occurred_at"),
                    value(buy, "occurred_at"),
                )
            })
        {
            let weights = pool
                .iter()
                .map(|buy| integer(value(buy, "amount")))
                .collect::<Result<Vec<_>>>()?;
            let total: BigInt = weights.iter().sum();
            let fee = if truthy(value(row, "fee")) {
                integer(value(row, "fee"))?
            } else {
                0.into()
            };
            if fee < 0.into()
                || total != &amount + &fee
                || truthy(value(row, "amount_includes_fee")) && fee != 0.into()
            {
                uncertain.insert(wallet);
                continue;
            }
            let parts = source_funds_grades::largest_remainder(&amount, &weights);
            if parts.iter().any(|a| *a <= 0.into()) {
                uncertain.insert(wallet);
                continue;
            }
            for ((buy, gross), part) in pool.drain(..).zip(weights).zip(parts) {
                history.root(buy, "fiat_purchase", &gross)?;
                history.links.entry(id.clone()).or_default().push(link(
                    &text(buy, "id"),
                    &id,
                    &part,
                    &gross,
                    "exchange_purchase",
                ));
            }
        } else {
            uncertain.insert(wallet);
        }
    }
    Ok(history)
}

impl History {
    /// Collapse repeated graph edges into one chronological entry per
    /// transaction. An outpoint also discloses its parent transaction, so
    /// require the parent's own permission even in a full report.
    pub fn disclosed_rounds(
        &self,
        active: &[Value],
        selected: &std::collections::BTreeSet<String>,
        mode: &str,
        overrides: &Value,
        target: &str,
        include_dimensions: bool,
    ) -> Vec<Value> {
        if selected.is_empty() {
            return Vec::new();
        }
        let mut visible = HashMap::new();
        for row in active {
            let txid = text(row, "external_id").to_ascii_lowercase();
            let show = source_funds_disclosure::public_transaction_id(
                row,
                mode,
                text(row, "id") == target,
                overrides,
            )
            .to_ascii_lowercase()
                == txid;
            *visible.entry(txid).or_insert(true) &= show;
        }
        let mut items = Vec::new();
        for txid in selected {
            let Some(round) = self.resolved.rounds.get(txid) else {
                continue;
            };
            let mut item = self.details[txid].clone();
            if visible.get(txid) == Some(&true) {
                replace(&mut item, "txid", s(txid.as_str()));
                if include_dimensions {
                    replace(
                        &mut item,
                        "input_count",
                        Value::Int(round.input_count.into()),
                    );
                    replace(
                        &mut item,
                        "output_count",
                        Value::Int(round.output_count.into()),
                    );
                    replace(&mut item, "network", s(round.network.as_str()));
                }
                if mode == "full" {
                    for (key, points) in [
                        ("own_inputs", round.input_outpoints()),
                        ("own_outputs", round.output_outpoints()),
                    ] {
                        let disclosed = points
                            .into_iter()
                            .filter(|point| {
                                point
                                    .split_once(':')
                                    .is_some_and(|(tx, _)| visible.get(tx) == Some(&true))
                            })
                            .map(s)
                            .collect();
                        replace(&mut item, key, Value::List(disclosed));
                    }
                }
            }
            items.push(item);
        }
        items.sort_by_key(|r| text(r, "occurred_at"));
        items
    }
}
