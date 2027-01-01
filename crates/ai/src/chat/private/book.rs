//! Ordinary active-book figures that Auto may send to the chosen provider.
//! Select fields from the already-redacted result. Never copy a nested
//! object wholesale, even when its parent is part of an ordinary report.
use crate::pyval::{field, int, pop, text};
use kassiber_envelope::{dict, get, s, set};
use kassiber_pyjson::{Key, Value};
use kassiber_pytext::{lower, strip};

fn currency(value: &str) -> bool {
    value.len() == 3 && value.bytes().all(|b| b.is_ascii_uppercase())
}

fn asset(value: &str) -> bool {
    (1..=24).contains(&value.len())
        && value
            .bytes()
            .all(|b| b.is_ascii_uppercase() || b.is_ascii_digit() || b == b'-')
}

// Several ledger metadata fields can be arbitrary import text. They are
// never a source of captions, instructions, or free-form price provenance.
fn permitted(name: &str, value: &str) -> bool {
    match name {
        "asset" | "outAsset" | "inAsset" | "out_asset" | "in_asset" => asset(value),
        "fiatCurrency" | "fiat_currency" => currency(value),
        "pair" | "cachePair" => value
            .rsplit_once('-')
            .is_some_and(|(base, quote)| asset(base) && currency(quote)),
        "pricingQuality" => matches!(
            value,
            "exact" | "provider_sample" | "coarse_fallback" | "missing"
        ),
        "pricingSourceKind" => matches!(
            value,
            "manual"
                | "manual_override"
                | "manual_rate_cache"
                | "fmv_provider"
                | "exchange_execution"
                | "generic_import"
                | "wallet_export"
                | "btcpay_wallet_export"
                | "btcpay_invoice"
                | "btcpay_payment"
                | "btcpay_payout"
        ),
        "pricingTimestamp" | "occurredAt" | "timestamp" | "fetched_at" | "fetchedAt"
        | "first_timestamp" | "last_timestamp" => {
            kassiber_pytext::iso_datetime(value).is_some()
                && !kassiber_envelope::occurred_at::is_unknown(value)
        }
        "granularity" => matches!(
            value,
            "second" | "minute" | "hour" | "day" | "daily" | "hourly" | "latest"
        ),
        "principal" | "rate_exact" => super::summary_amount(value).is_some(),
        "direction" => matches!(value, "inbound" | "outbound"),
        _ => true,
    }
}

fn fields(value: &Value, names: &str) -> Value {
    let mut out = Value::Dict(Vec::new());
    for name in names.split_ascii_whitespace() {
        if let Some(
            v @ (Value::Null | Value::Bool(_) | Value::Int(_) | Value::Float(_) | Value::Str(_)),
        ) = get(value, name)
        {
            if !matches!(v, Value::Str(value) if !value.as_str().is_some_and(|t| permitted(name, t)))
            {
                set(&mut out, name, v.clone());
            }
        }
    }
    out
}

fn section(out: &mut Value, data: &Value, key: &str, select: impl Fn(&Value) -> Value) {
    let value = match get(data, key) {
        Some(Value::List(rows)) => Value::List(rows.iter().map(select).collect()),
        Some(row @ Value::Dict(_)) => select(row),
        Some(Value::Null) => Value::Null,
        _ => return,
    };
    set(out, key, value);
}

fn scalar_list(out: &mut Value, data: &Value, key: &str, include: impl Fn(&Value) -> bool) {
    if let Some(Value::List(items)) = get(data, key) {
        set(
            out,
            key,
            Value::List(items.iter().filter(|v| include(v)).cloned().collect()),
        );
    }
}

fn money(row: &mut Value, old: &str, new: &str, known: bool) {
    let amount = match pop(row, old) {
        v @ (Value::Int(_) | Value::Float(_)) if known => v,
        _ => Value::Null,
    };
    set(row, new, amount);
}

fn prepare_transaction(row: &mut Value, reference: Option<&str>) {
    let priced = text(field(row, "fiatCurrency")).is_some_and(|s| currency(&s));
    money(row, "eur", "fiatValue", priced);
    money(row, "rate", "rate", priced);
    let pair = field(row, "pair");
    if matches!(pair, Value::Dict(_)) {
        // desktop/resolve restores the signed principal only for an exact
        // internal ID. An external or qualified txid keeps the grouped amount.
        let focused = reference.is_some_and(|query| {
            text(field(row, "id")).is_some_and(|id| lower(&id) == lower(strip(query)))
        });
        let role = if focused || get(pair, "crossAsset") == Some(&Value::Bool(true)) {
            "principal"
        } else if get(pair, "type") == Some(&s("transfer")) {
            "fee"
        } else {
            "larger_leg"
        };
        set(row, "amountRole", s(role));
    }
}

/// The desktop uses historic EUR names for amounts in any book currency.
/// Normalize the chat copy before either a detailed reply or a minimized
/// disclosure. Do not change the native rows used for accounting and charts.
pub(crate) fn prepare_figures(name: &str, args: &Value, data: &mut Value) {
    let reference = match name {
        "ui.transactions.resolve" => text(field(args, "query")),
        "ui.transactions.review_context" => text(field(args, "transaction")),
        _ => None,
    };
    let sections: &[&str] = match name {
        "ui.transactions.list" | "ui.transactions.search" => &["txs"],
        "ui.transactions.extremes" => &["largest", "smallest"],
        "ui.transactions.resolve" | "ui.transactions.review_context" => &["transaction"],
        "ui.overview.snapshot" => {
            // These fallback to a past transaction or a zero sentinel.
            pop(data, "priceEur");
            pop(data, "priceUsd");
            &["fiat"]
        }
        "ui.reports.capital_gains" => &["rows", "totals", "breakdown"],
        _ => return,
    };
    let book_currency = text(field(data, "fiatCurrency")).is_some_and(|s| currency(&s));
    let Value::Dict(values) = data else { return };
    for (key, value) in values {
        let Key::Str(key) = key else { continue };
        if !key.as_str().is_some_and(|s| sections.contains(&s)) {
            continue;
        }
        let rows = match value {
            Value::List(items) => items.as_mut_slice(),
            item @ Value::Dict(_) => std::slice::from_mut(item),
            _ => continue,
        };
        for row in rows {
            match key.as_str() {
                Some("fiat") => {
                    let c = field(row, "completeness");
                    let state = text(field(c, "state"));
                    let current = text(field(row, "fiatCurrency")).is_some_and(|s| currency(&s))
                        && state.as_deref() != Some("stale");
                    let missing = field(c, "marketRateMissing");
                    // The overview also uses "unavailable" for a missing quote
                    // with complete journals. Only market figures need that quote.
                    let available = state.as_deref() != Some("unavailable");
                    let market = current && available && missing == &Value::Bool(false);
                    let basis = current
                        && (available || missing == &Value::Bool(true))
                        && (field(c, "costBasisComplete") == &Value::Bool(true)
                            || field(c, "bookedBasisOnly") == &Value::Bool(true));
                    money(row, "eurBalance", "marketValue", market);
                    money(row, "eurCostBasis", "costBasis", basis);
                    money(row, "eurUnrealized", "unrealized", market && basis);
                    money(row, "eurRealizedYTD", "realizedYTD", basis);
                }
                Some("rows" | "totals" | "breakdown") => {
                    for key in ["cost", "proceeds", "income", "gainLoss"] {
                        let old = format!("{key}Eur");
                        if get(row, &old).is_some() {
                            money(row, &old, key, book_currency);
                        }
                    }
                }
                _ => prepare_transaction(row, reference.as_deref()),
            }
        }
    }
}

fn wallet(row: &Value) -> Value {
    let mut out = fields(row, "id label kind chain network sync_mode transaction_count last_transaction_at last_synced_at sync_status deprecated journals_stale completeness_class");
    section(&mut out, row, "account", |v| fields(v, "label"));
    section(&mut out, row, "scan_bounds", |v| {
        fields(v, "first_transaction_at last_transaction_at undated_transactions history_before_first_transaction")
    });
    out
}

fn transaction_kind(value: &str) -> bool {
    matches!(
        value,
        "buy"
            | "sell"
            | "spend"
            | "withdrawal"
            | "deposit"
            | "transfer"
            | "swap"
            | "fee"
            | "customer_payment"
            | "refund"
            | "gift"
            | "lost"
            | "donation"
            | "stolen"
            | "income"
            | "wages"
            | "airdrop"
            | "hardfork"
            | "hard_fork"
            | "mining"
            | "mining_reward"
            | "staking"
            | "interest"
            | "lending_interest"
            | "routing_income"
            | "channel_open"
            | "channel_close"
            | "lnd_invoice"
            | "cln_invoice"
            | "ln_invoice"
            | "lnd_pay"
            | "cln_pay"
            | "ln_pay"
    )
}

pub(in crate::chat) fn observation(row: &Value) -> Value {
    let mut out = fields(row, "id principal asset occurredAt timeUnknown direction");
    if let Some(kind) = text(field(row, "kind")).filter(|v| transaction_kind(v)) {
        set(&mut out, "kind", s(kind));
    }
    if get(row, "timeUnknown") == Some(&Value::Bool(true))
        || get(row, "occurredAt").is_some()
            && !matches!(get(&out, "occurredAt"), Some(Value::Str(_)))
    {
        crate::pyval::pop(&mut out, "occurredAt");
        set(&mut out, "timeUnknown", Value::Bool(true));
    }
    out
}

// A tie is clipped to the requested page before prepare_figures sees it.
// Retain the same typed facts for all choices in that snapshot.
pub(in crate::chat) fn tied_observation(row: &Value) -> Value {
    let mut row = row.clone();
    prepare_transaction(&mut row, None);
    priced_observation(&row)
}

pub(super) fn priced_observation(row: &Value) -> Value {
    let mut out = fields(row, "account principalMsat feeMsat fiatCurrency fiatValue rate amountRole pricingSourceKind pricingQuality pricingTimestamp excluded");
    if let Value::Dict(values) = observation(row) {
        if let Value::Dict(result) = &mut out {
            result.extend(values);
        }
    }
    out
}

fn transaction(row: &Value) -> Value {
    let mut out = priced_observation(row);
    if let (Value::Dict(dst), Value::Dict(extra)) = (&mut out, fields(row, "chain network amountSat feeSat pricedAmountSat paymentMsat reviewStatus queueStatus taxable atRegime atCategory conf internal")) {
        dst.extend(extra);
    }
    if let Some(kind) = text(field(row, "kindOverride")).filter(|v| transaction_kind(v)) {
        set(&mut out, "kindOverride", s(kind));
    }
    section(&mut out, row, "pair", |v| {
        fields(
            v,
            "type kind policy outWallet inWallet outAsset inAsset outAmountSat inAmountSat feeSat feeKind crossAsset",
        )
    });
    out
}

fn flow(row: &Value) -> Value {
    fields(row, "wallet asset tx_count inbound_count outbound_count inbound_amount inbound_amount_msat outbound_amount outbound_amount_msat fee_amount fee_amount_msat first_transaction_at last_transaction_at")
}

fn holding(row: &Value) -> Value {
    fields(row, "wallet account asset quantity quantity_msat avg_cost cost_basis market_value unrealized_pnl")
}

fn overview(data: &Value) -> Value {
    // priceEur/priceUsd can fall back to a transaction or a zero sentinel.
    // Only the book's actual market quote carries a timestamp and currency.
    let mut out = fields(data, "status reason as_of");
    section(&mut out, data, "status", |v| {
        fields(v, "transactionCount needsJournals quarantines")
    });
    section(&mut out, data, "marketRate", |v| {
        fields(
            v,
            "asset fiatCurrency pair rate timestamp fetchedAt granularity",
        )
    });
    section(&mut out, data, "balanceSummary", |v| {
        fields(
            v,
            "totalBtc status source needsJournals quarantines duplicateOutpointAdjustmentBtc chainWalletCount bookWalletCount transactionWalletCount",
        )
    });
    section(&mut out, data, "connections", |v| {
        let mut connection = fields(v, "id kind label status lastSyncAt lastTransactionAt balance balanceSource bookBalance chainBalance chainLastSeenAt transactionCount deprecated chain network");
        section(&mut connection, v, "coverage", |c| {
            fields(
                c,
                "completeness_class covered_from covered_through freshness_state needs_action",
            )
        });
        connection
    });
    section(&mut out, data, "otherAssets", |v| {
        fields(v, "asset source walletCount quantity quantityUnits fiatCurrency rate basisComplete basisQuantity costBasis partialCostBasis marketValue unrealized")
    });
    section(&mut out, data, "fiat", |v| {
        let mut fiat = fields(v, "fiatCurrency marketValue costBasis unrealized realizedYTD realizedTaxYearStart realizedTimezone");
        section(&mut fiat, v, "completeness", |c| {
            fields(c, "state costBasisComplete bookedBasisOnly quarantineCount quarantinedInboundMsat quarantinedOutboundMsat basisCoveredMsat basisUncoveredMsat earliestIncompleteAt missingPriceCount marketRateMissing")
        });
        section(&mut fiat, v, "availability", |a| {
            fields(a, "status reason as_of")
        });
        fiat
    });
    out
}

fn timeline(out: &mut Value, data: &Value) {
    section(out, data, "buckets", |v| {
        fields(v, "slot count gaps reviews questions matches missing")
    });
    section(out, data, "cells", |v| {
        let mut cell = fields(v, "id slot lane count review firstGap jumpGap jumpReview firstQuestion firstMatch firstMissing");
        scalar_list(&mut cell, v, "collateral", |id| matches!(id, Value::Str(_)));
        cell
    });
    section(out, data, "events", |v| {
        fields(
            v,
            "id slot lane pos nextGap nextReview nextQuestion nextMatch nextMissing",
        )
    });
    scalar_list(out, data, "wallets", |name| matches!(name, Value::Str(_)));
}

fn gains(data: &Value) -> Value {
    let mut out = fields(data, "status reason as_of jurisdictionCode fiatCurrency year method asset rows_shown rows_truncated e1kvApplies longTermDays taxYearStart timezone yearLabel row_note");
    for key in ["status", "journal_status"] {
        section(&mut out, data, key, |v| {
            fields(v, "needsJournals quarantines lastProcessedAt")
        });
    }
    if get(data, "status") == Some(&s("unavailable"))
        || field(field(data, "status"), "needsJournals") == &Value::Bool(true)
    {
        for key in ["totals", "rows", "kennzahlRows"] {
            set(&mut out, key, Value::Null);
        }
        return out;
    }
    if int(field(field(data, "status"), "quarantines")).is_some_and(|n| n > 0) {
        set(&mut out, "figures_incomplete", Value::Bool(true));
        if int(field(field(data, "totals"), "rowCount")) == Some(0) {
            // Nothing booked is not evidence that the gain is zero.
            for key in ["totals", "rows", "kennzahlRows"] {
                set(&mut out, key, Value::Null);
            }
            return out;
        }
    }
    section(&mut out, data, "rows", |v| {
        fields(v, "disposed type transactionId asset entryType quantityMsat atCategory kennzahl cost proceeds income gainLoss")
    });
    section(&mut out, data, "totals", |v| {
        fields(v, "rowCount cost proceeds income gainLoss")
    });
    section(&mut out, data, "breakdown", |v| {
        fields(
            v,
            "key rowCount transactionCount cost proceeds income gainLoss",
        )
    });
    section(&mut out, data, "kennzahlRows", |v| {
        fields(
            v,
            "code label form formSection amountEurCents rowCount source",
        )
    });
    section(&mut out, data, "countryFigures", |v| {
        if get(v, "status") != Some(&s("ok")) {
            return fields(v, "status provisional");
        }
        let mut figures = fields(v, "status provisional net_gain outside p22_3 mining short_box long_box short_gain long_gain ordinary_income fee_cost wealth_total income_total realized_gain line_14 line_18 line_19 line_23 case_iv_income net_gains annual_exempt_amount gains_above_aea misc_income saldo rcm casilla_0304 base return_revenue income_receipts_rounded total return_income");
        for key in ["p23", "p22_3_verdict"] {
            section(&mut figures, v, key, |verdict| {
                fields(verdict, "limit result amount")
            });
        }
        figures
    });
    out
}

pub(super) fn project(name: &str, args: &Value, result: &Value) -> Option<Value> {
    if get(result, "ok") != Some(&Value::Bool(true)) {
        return None;
    }
    let data = get(get(result, "envelope")?, "data")?;
    let mut out = fields(data, "status reason as_of");
    match name {
        "ui.review.cases" => {
            out = fields(
                data,
                "input_version fiat_currency waiting_count next_cursor",
            );
            section(&mut out, data, "freshness", |v| {
                fields(v, "status is_current needs_processing")
            });
            section(&mut out, data, "cases", |case| {
                let mut row = fields(
                    case,
                    "case_id transaction_id direction asset occurred_at reason waiting_count",
                );
                scalar_list(&mut row, case, "supported_operations", |v| {
                    matches!(v, Value::Str(_))
                });
                row
            });
        }
        "ui.wallets.list" => {
            section(&mut out, data, "wallets", wallet);
            section(&mut out, data, "summary", |v| {
                fields(v, "count transaction_count needs_journals")
            });
        }
        "ui.wallets.groups.list" => {
            section(&mut out, data, "groups", |group| {
                let mut row = fields(
                    group,
                    "group version label network balance_msat utxos overlap stale",
                );
                section(&mut row, group, "accounts", |account| {
                    fields(account, "wallet name available balance_msat utxos stale")
                });
                row
            });
        }
        "ui.transactions.list" | "ui.transactions.search" if get(data, "txs").is_some() => {
            // hide_cursor has already replaced the database cursor with a turn-local handle.
            out = fields(
                data,
                "total count hasMore nextCursor firstTied journalsCurrent snapshot scale",
            );
            section(&mut out, data, "txs", transaction);
            if get(data, "snapshot").is_some() {
                timeline(&mut out, data);
            }
        }
        "ui.transactions.resolve" | "ui.transactions.review_context" => {
            if get(args, "history_limit").is_some()
                || (name == "ui.transactions.resolve"
                    && get(args, "include_evidence") == Some(&Value::Bool(true)))
                || ["include_graph", "include_privacy"]
                    .iter()
                    .any(|key| get(args, key) == Some(&Value::Bool(true)))
            {
                return None;
            }
            out = fields(data, "sharedExternalIdCount");
            section(&mut out, data, "transaction", transaction);
            if get(args, "include_evidence") == Some(&Value::Bool(true)) {
                for key in ["evidence", "attachments"] {
                    section(&mut out, data, key, crate::projections::auto_evidence);
                }
            }
        }
        "ui.rates.summary" => {
            section(&mut out, data, "pairs", |pair| {
                let mut row = fields(pair, "pair sample_count first_timestamp last_timestamp");
                section(&mut row, pair, "latest", |v| {
                    fields(v, "timestamp rate rate_exact fetched_at granularity")
                });
                row
            });
            section(&mut out, data, "summary", |v| {
                fields(v, "cached_pair_count")
            });
        }
        "ui.rates.coverage" => {
            section(&mut out, data, "items", |v| {
                fields(v, "id date wallet direction asset amountMsat fiatCurrency cachePair cacheHasRate cacheRateAt")
            });
            section(&mut out, data, "summary", |v| {
                fields(v, "active_transactions priced_transactions missing_price_transactions cache_coverable_missing cache_uncovered_missing")
            });
        }
        "ui.reports.summary" => {
            out = fields(data, "status reason as_of wallet fiat_currency tax_country gains_algorithm last_processed_at processed_tx_count");
            section(&mut out, data, "metrics", |v| {
                fields(v, "wallets_in_scope assets_in_scope active_transactions excluded_transactions inbound_transactions outbound_transactions journal_entries quarantines priced_transactions first_transaction_at last_transaction_at")
            });
            section(&mut out, data, "holdings", holding);
            section(&mut out, data, "realized", |v| {
                fields(v, "proceeds cost_basis gain_loss")
            });
            let metrics = field(data, "metrics");
            if int(field(metrics, "quarantines")).is_some_and(|n| n > 0)
                || matches!((int(field(metrics,"priced_transactions")), int(field(metrics,"active_transactions"))), (Some(p),Some(n)) if p < n)
            {
                // A zero booked total can mean every row was quarantined.
                set(&mut out, "holdings", Value::Null);
                set(&mut out, "realized", Value::Null);
                set(&mut out, "figures_incomplete", Value::Bool(true));
            }
            for key in ["asset_flow", "wallet_flow"] {
                section(&mut out, data, key, flow);
            }
            section(&mut out, data, "transfer_pairs", |v| {
                fields(v, "pair_type kind policy swap_fee_msat swap_fee_kind out_occurred_at out_wallet out_asset out_amount_msat out_fee_msat in_occurred_at in_wallet in_asset in_amount_msat in_fee_msat")
            });
        }
        "ui.reports.balance_sheet" | "ui.reports.portfolio_summary" => {
            out = fields(data, "status reason as_of fiat_currency");
            section(&mut out, data, "rows", holding);
            section(&mut out, data, "totals_by_asset", holding);
            section(&mut out, data, "summary", |v| {
                fields(v, "row_count asset_count")
            });
        }
        "ui.reports.balance_history" => {
            out = fields(data, "status reason as_of fiat_currency");
            section(&mut out, data, "rows", |v| {
                fields(
                    v,
                    "period_start period_end asset quantity cumulative_cost_basis market_value",
                )
            });
            section(&mut out, data, "summary", |v| {
                fields(v, "row_count total_row_count truncated")
            });
        }
        "ui.reports.tax_summary" => {
            out = fields(data, "status reason as_of fiat_currency");
            section(&mut out, data, "indicative_tax", |v| {
                let mut tax = fields(v, "jurisdiction tax_year status rate basis special_rate_gains_eur_cents special_rate_losses_eur_cents special_rate_base_eur_cents estimated_tax_eur_cents");
                for key in ["notes", "withheld_by"] {
                    scalar_list(&mut tax, v, key, |v| matches!(v, Value::Str(_)));
                }
                section(&mut tax, v, "progressive_rate_amounts_eur_cents", |p| {
                    fields(p, "801")
                });
                tax
            });
            scalar_list(&mut out, data, "available_years", |v| {
                matches!(v, Value::Int(_))
            });
            section(&mut out, data, "filters", |v| fields(v, "year"));
            section(&mut out, data, "rows", |v| {
                fields(v, "row_type year asset transaction_type capital_gains_type quantity quantity_msat proceeds cost_basis gain_loss count total_swap_fee_msat")
            });
            section(&mut out, data, "summary", |v| {
                fields(v, "row_count available_year_count")
            });
        }
        "ui.reports.capital_gains" => out = gains(data),
        "ui.overview.snapshot" => out = overview(data),
        _ => return None,
    }
    Some(dict([
        ("ok", Value::Bool(true)),
        ("envelope", dict([("data", out)])),
        ("details_withheld", Value::Bool(true)),
    ]))
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::executor::model_copy;
    use crate::projections::{partial_basis_for_ai, stale_journal_figures_for_ai};
    use kassiber_pytext::loads;

    fn projected(name: &str, json: &str) -> Value {
        projected_with_args(name, &Value::Null, json)
    }

    fn projected_with_args(name: &str, args: &Value, json: &str) -> Value {
        let mut data = partial_basis_for_ai(
            name,
            stale_journal_figures_for_ai(name, loads(json).unwrap()),
        );
        prepare_figures(name, args, &mut data);
        let result = dict([
            ("ok", Value::Bool(true)),
            ("envelope", dict([("data", data)])),
        ]);
        let out = project(name, args, &result).unwrap();
        let wire = model_copy(&out);
        assert!(!wire.contains("canary"), "{wire}");
        field(field(&out, "envelope"), "data").clone()
    }

    fn item<'a>(data: &'a Value, key: &str, index: usize) -> &'a Value {
        let Value::List(items) = field(data, key) else {
            panic!("missing {key}")
        };
        &items[index]
    }

    #[test]
    fn exact_pair_lookups_show_the_selected_principal_and_keep_the_actual_fee() {
        for (name, key) in [
            ("ui.transactions.resolve", "query"),
            ("ui.transactions.review_context", "transaction"),
        ] {
            let args = dict([(key, s("  LEG-a  "))]);
            let transfer = projected_with_args(
                name,
                &args,
                r#"{"transaction":{"id":"leg-a","amountSat":-12000,"feeSat":45,
                "pair":{"type":"transfer","outAmountSat":12000,"inAmountSat":12000}}}"#,
            );
            let tx = field(&transfer, "transaction");
            assert_eq!(field(tx, "amountRole"), &s("principal"));
            assert_eq!(int(field(tx, "amountSat")), Some(-12000));
            assert_eq!(int(field(tx, "feeSat")), Some(45));

            let swap = projected_with_args(
                name,
                &args,
                r#"{"transaction":{"id":"leg-a","amountSat":9500,"feeSat":0,
                "pair":{"type":"swap","outAmountSat":10000,"inAmountSat":9500}}}"#,
            );
            let tx = field(&swap, "transaction");
            assert_eq!(field(tx, "amountRole"), &s("principal"));
            assert_eq!(int(field(tx, "amountSat")), Some(9500));

            let grouped = projected_with_args(
                name,
                &dict([(key, s("external-txid"))]),
                r#"{"transaction":{"id":"leg-a","amountSat":-45,"feeSat":45,
                "pair":{"type":"transfer","outAmountSat":12000,"inAmountSat":12000}}}"#,
            );
            assert_eq!(
                field(field(&grouped, "transaction"), "amountRole"),
                &s("fee")
            );
        }
    }

    #[test]
    fn both_legs_survive_a_zero_fee_transfer_and_an_unequal_swap() {
        let page = projected(
            "ui.transactions.list",
            r#"{"txs":[
          {"kind":"deposit","amountSat":0,"eur":0,"fiatCurrency":"EUR",
          "pair":{"type":"transfer","policy":"carrying-value","outWallet":"Savings","inWallet":"Reserve",
                  "outAsset":"BTC","inAsset":"BTC","outAmountSat":1966456,"inAmountSat":1966456,"feeSat":0,"notes":"canary"}},
          {"amountSat":-2400000,"fiatCurrency":"EUR","eur":-1866.8688,"pair":{"type":"swap","kind":"chain-swap",
          "outAsset":"BTC","outAmountSat":2400000,"inAsset":"LBTC","inAmountSat":2338000,"feeSat":63350,"feeKind":"combined","id":"canary"}}
        ]}"#,
        );
        let tx = item(&page, "txs", 0);
        assert_eq!(field(tx, "amountRole"), &s("fee"));
        assert_eq!(int(field(tx, "amountSat")), Some(0));
        let pair = field(tx, "pair");
        assert_eq!(int(field(pair, "outAmountSat")), Some(1966456));
        assert_eq!(int(field(pair, "inAmountSat")), Some(1966456));
        let tx = item(&page, "txs", 1);
        assert_eq!(field(tx, "amountRole"), &s("larger_leg"));
        let pair = field(tx, "pair");
        assert_eq!(int(field(pair, "outAmountSat")), Some(2400000));
        assert_eq!(int(field(pair, "inAmountSat")), Some(2338000));
        assert_eq!(field(pair, "inAsset"), &s("LBTC"));
        assert_eq!(field(pair, "feeKind"), &s("combined"));
    }

    #[test]
    fn typed_prices_and_dates_only_and_no_unlabelled_money() {
        let page = projected(
            "ui.transactions.list",
            r#"{"txs":[
          {"occurredAt":"1970-01-01T00:00:00Z","kind":"canary","kindOverride":"canary",
           "fiatCurrency":"canary","eur":123,"rate":7,"pricingSourceKind":"canary","pricingMethod":"canary",
           "pricingQuality":"canary","pricingTimestamp":"canary","pricingPair":"canary","pricingGranularity":"canary"},
          {"occurredAt":"2026-03-01T11:00:00Z","timeUnknown":true,"eur":-123.45,"fiatCurrency":"USD",
           "pricingQuality":"coarse_fallback","pricingSourceKind":"fmv_provider","rate":5800},
          {"occurredAt":"2026-01-19T13:22:05Z","fiatCurrency":"EUR","pricingQuality":"provider_sample","eur":32}
        ]}"#,
        );
        for n in [0, 1] {
            let tx = item(&page, "txs", n);
            assert_eq!(get(tx, "timeUnknown"), Some(&Value::Bool(true)));
            assert!(get(tx, "occurredAt").is_none() && get(tx, "eur").is_none());
        }
        let missing = item(&page, "txs", 0);
        assert_eq!(get(missing, "fiatValue"), Some(&Value::Null));
        assert_eq!(get(missing, "rate"), Some(&Value::Null));
        let usd = item(&page, "txs", 1);
        assert_eq!(field(usd, "fiatValue"), &Value::Float(-123.45));
        assert_eq!(field(usd, "fiatCurrency"), &s("USD"));
        assert_eq!(field(usd, "pricingQuality"), &s("coarse_fallback"));
        let dated = item(&page, "txs", 2);
        assert_eq!(field(dated, "occurredAt"), &s("2026-01-19T13:22:05Z"));
        assert_eq!(field(dated, "pricingQuality"), &s("provider_sample"));
        let prices = projected(
            "ui.rates.summary",
            r#"{"pairs":[{"pair":"BTC-EUR",
             "latest":{"source":"canary","method":"canary","granularity":"canary","rate_exact":"12345.6789"}}]}"#,
        );
        assert_eq!(
            field(field(item(&prices, "pairs", 0), "latest"), "rate_exact"),
            &s("12345.6789")
        );
    }

    #[test]
    fn missing_market_quote_keeps_booked_figures_only_for_current_journals() {
        let name = "ui.overview.snapshot";
        for (state, missing, complete, expected) in [
            ("unavailable", true, true, true),
            ("unavailable", false, false, false),
            ("incomplete", true, false, false),
            ("stale", true, true, false),
        ] {
            let json = format!(
                r#"{{"fiat":{{"fiatCurrency":"USD","eurBalance":0,"eurCostBasis":250,
                "eurUnrealized":-250,"eurRealizedYTD":-15,
                "completeness":{{"state":"{state}","marketRateMissing":{missing},"costBasisComplete":{complete}}}}}}}"#
            );
            let mut detailed = loads(&json).unwrap();
            prepare_figures(name, &Value::Null, &mut detailed);
            for data in [detailed, projected(name, &json)] {
                let fiat = field(&data, "fiat");
                assert_eq!(get(fiat, "marketValue"), Some(&Value::Null));
                assert_eq!(get(fiat, "unrealized"), Some(&Value::Null));
                for (key, amount) in [("costBasis", 250), ("realizedYTD", -15)] {
                    let value = if expected {
                        Value::from(amount)
                    } else {
                        Value::Null
                    };
                    assert_eq!(get(fiat, key), Some(&value), "{state} {key}");
                }
            }
        }
    }

    #[test]
    fn missing_and_partial_valuations_are_never_shown_as_zero_or_complete() {
        let missing = projected(
            "ui.overview.snapshot",
            r#"{"priceEur":123,"priceUsd":245,
            "balanceSummary":{"totalBtc":0.12},"connections":[{"label":"A","status":"behind","coverage":{"freshness_state":"behind","details":"canary"}}],
            "fiat":{"fiatCurrency":"USD","eurBalance":0,"eurCostBasis":0,"eurUnrealized":0,"eurRealizedYTD":0,
            "completeness":{"state":"partial","marketRateMissing":true,"costBasisComplete":false,"missingPriceCount":3}},
            "otherAssets":[{"asset":"ETH","quantityUnits":200000000000,"basisComplete":false,"basisQuantity":1,"costBasis":20,"memo":"canary"}]}"#,
        );
        assert!(get(&missing, "priceEur").is_none() && get(&missing, "priceUsd").is_none());
        assert_eq!(
            field(item(&missing, "connections", 0), "status"),
            &s("behind")
        );
        let fiat = field(&missing, "fiat");
        for key in ["marketValue", "costBasis", "unrealized", "realizedYTD"] {
            assert_eq!(get(fiat, key), Some(&Value::Null));
        }
        let eth = item(&missing, "otherAssets", 0);
        assert_eq!(get(eth, "costBasis"), Some(&Value::Null));
        assert_eq!(int(field(eth, "partialCostBasis")), Some(20));
        assert_eq!(int(field(eth, "quantityUnits")), Some(200000000000));
        let quoted = projected(
            "ui.overview.snapshot",
            r#"{"marketRate":{"pair":"BTC-EUR","fiatCurrency":"EUR","timestamp":"2026-03-04T12:23:22Z","rate":61000,"method":"canary"},
            "fiat":{"fiatCurrency":"EUR","eurBalance":300,"eurCostBasis":250,"eurUnrealized":50,"eurRealizedYTD":0,
            "completeness":{"state":"partial","marketRateMissing":false,"costBasisComplete":false,"bookedBasisOnly":true}}}"#,
        );
        let fiat = field(&quoted, "fiat");
        assert_eq!(
            field(field(&quoted, "marketRate"), "timestamp"),
            &s("2026-03-04T12:23:22Z")
        );
        assert_eq!(int(field(fiat, "costBasis")), Some(250));
        assert_eq!(int(field(fiat, "unrealized")), Some(50));
        assert_eq!(int(field(fiat, "realizedYTD")), Some(0));
        assert_eq!(
            field(field(fiat, "completeness"), "bookedBasisOnly"),
            &Value::Bool(true)
        );
    }

    #[test]
    fn form_cents_are_independent_of_page_breakdown_and_full_year_totals() {
        let data = projected(
            "ui.reports.capital_gains",
            r#"{
           "fiatCurrency":"EUR","rows_shown":50,"rows_truncated":true,"totals":{"rowCount":78,"gainLossEur":7878.67},
           "breakdown":[{"key":"174","rowCount":75,"gainLossEur":7119.65,"transactionIds":["canary"]},
                  {"key":"tax_free","rowCount":3,"gainLossEur":759.02}],
           "kennzahlRows":[{"code":"174","amountEurCents":711968,"amount":7119.68,"note":"canary"}],
           "indicativeTax":{"amount":"canary"},"countryFigures":{"status":"ok","provisional":true,"net_gain":72,"notes":["canary"]}
        }"#,
        );
        assert_eq!(
            field(field(&data, "totals"), "gainLoss"),
            &Value::Float(7878.67)
        );
        assert_eq!(
            field(item(&data, "breakdown", 0), "gainLoss"),
            &Value::Float(7119.65)
        );
        assert_eq!(
            int(field(item(&data, "kennzahlRows", 0), "amountEurCents")),
            Some(711968)
        );
        assert_eq!(
            field(field(&data, "countryFigures"), "provisional"),
            &Value::Bool(true)
        );
        for json in [
            r#"{"status":{"needsJournals":true},"totals":{"gainLossEur":34},"kennzahlRows":[{"label":"canary"}]}"#,
            r#"{"status":{"needsJournals":false,"quarantines":3},"totals":{"rowCount":0,"gainLossEur":0},"kennzahlRows":[{"label":"canary"}]}"#,
        ] {
            let stale = projected("ui.reports.capital_gains", json);
            for key in ["rows", "totals", "kennzahlRows"] {
                assert_eq!(get(&stale, key), Some(&Value::Null));
            }
        }
    }

    #[test]
    fn a_wallet_group_is_a_financial_summary_and_errors_never_become_one() {
        let groups = projected(
            "ui.wallets.groups.list",
            r#"{"groups":[{"group":"g","network":"main","label":"Savings","balance_msat":42,
            "accounts":[{"wallet":"A","available":true,"balance_msat":42,"descriptor":"canary"}],"config":"canary"}]}"#,
        );
        let group = item(&groups, "groups", 0);
        assert_eq!(field(group, "label"), &s("Savings"));
        assert_eq!(
            int(field(item(group, "accounts", 0), "balance_msat")),
            Some(42)
        );
        let error =
            loads(r#"{"ok":false,"reason":"canary","envelope":{"data":{"groups":[]}}}"#).unwrap();
        assert!(project("ui.wallets.groups.list", &Value::Null, &error).is_none());
    }
}
