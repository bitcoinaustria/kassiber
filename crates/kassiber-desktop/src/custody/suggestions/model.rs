//! Transfer candidates as the suggestions card decides them (`components/review/transferModel.ts`,
//! `suggestionReason.ts`).

use serde_json::Value;

use crate::i18n::{t, tc, tr};

pub fn s(v: &Value, k: &str) -> String {
    match v.get(k) {
        Some(Value::String(x)) => x.clone(),
        Some(Value::Number(n)) => n.to_string(),
        _ => String::new(),
    }
}

fn num(v: &Value, k: &str) -> f64 {
    v[k].as_f64().unwrap_or(0.0)
}

pub fn candidate_key(c: &Value) -> String {
    format!("{}->{}", s(c, "out_id"), s(c, "in_id"))
}

/// `candidateTerms`: a matching rule's kind and treatment, else the matcher's default.
pub fn candidate_terms(c: &Value) -> (String, String) {
    let rule = &c["rule_match"];
    let pick = |rk: &str, dk: &str| {
        rule[rk]
            .as_str()
            .filter(|v| !v.is_empty())
            .map(str::to_owned)
            .unwrap_or_else(|| s(c, dk))
    };
    (
        pick("kind", "default_kind"),
        pick("policy", "default_policy"),
    )
}

pub fn conflict_size(c: &Value) -> u64 {
    c["conflict_size"].as_u64().unwrap_or(1)
}

/// `needsReview`: not exact, or competing for one of its sides.
pub fn needs_review(c: &Value) -> bool {
    s(c, "confidence") != "exact" || conflict_size(c) > 1
}

const BITCOIN_SWAP_KINDS: [&str; 6] = [
    "chain-swap",
    "peg-in",
    "peg-out",
    "reverse-submarine-swap",
    "submarine-swap",
    "swap-refund",
];
pub const BITCOIN_ASSETS: [&str; 5] = ["BTC", "XBT", "XXBT", "LBTC", "L-BTC"];

pub fn is_bitcoin(asset: &str) -> bool {
    BITCOIN_ASSETS.contains(&asset.to_uppercase().as_str())
}

/// `moveType`: `transfer`, `bitcoinSwap` or `swap`.
pub fn move_type(c: &Value) -> &'static str {
    if s(c, "out_asset").to_uppercase() == s(c, "in_asset").to_uppercase() {
        return "transfer";
    }
    if s(c, "candidate_type") == "transfer"
        || BITCOIN_SWAP_KINDS.contains(&s(c, "default_kind").as_str())
    {
        return "bitcoinSwap";
    }
    "swap"
}

/// `formatBtc`: `₿ 0.25000000`.
fn format_btc(q: f64) -> String {
    format!("₿ {:.8}", q.abs())
}

/// `formatUiNumber(q, {maximumFractionDigits: 8})`.
fn ui_number(q: f64) -> String {
    let txt = format!("{q:.8}");
    let txt = txt.trim_end_matches('0').trim_end_matches('.').to_owned();
    let (int, frac) = txt
        .split_once('.')
        .map(|(a, b)| (a.to_owned(), Some(b.to_owned())))
        .unwrap_or((txt.clone(), None));
    let (sep, dec) = match crate::i18n::lang() {
        crate::i18n::Lang::En => (',', '.'),
        crate::i18n::Lang::De => ('\u{a0}', ','),
        crate::i18n::Lang::DeDe => ('.', ','),
        crate::i18n::Lang::DeCh => ('’', '.'),
    };
    let mut g = String::new();
    for (i, ch) in int.chars().enumerate() {
        if i > 0 && (int.len() - i) % 3 == 0 {
            g.push(sep);
        }
        g.push(ch);
    }
    match frac {
        Some(f) => format!("{g}{dec}{f}"),
        None => g,
    }
}

/// `legAmount`: ₿ for bitcoin on any rail, the asset's own unit otherwise (msat scale).
pub fn leg_amount(msat: f64, asset: &str) -> String {
    let q = msat.abs() / 100_000_000_000.0;
    if is_bitcoin(asset) {
        format_btc(q)
    } else {
        format!("{} {asset}", ui_number(q))
    }
}

/// `sats`: whole sats in the UI locale.
pub fn sats(msat: f64) -> String {
    format!(
        "{} sats",
        crate::format::count((msat.abs() / 1000.0).round() as usize)
    )
}

/// `formatShortDate`: `2024-03-01 10:00`.
pub fn short_date(v: &str) -> String {
    if v.is_empty() {
        return "—".into();
    }
    let n = v.replace('T', " ");
    let n = n.strip_suffix('Z').unwrap_or(&n).to_owned();
    n.chars().take(16).collect()
}

fn epoch(v: &str) -> Option<f64> {
    crate::format::parse_ts(v)
}

/// `suggestionReason`: the shared evidence, otherwise how close the amounts and times are.
pub fn reason(c: &Value) -> String {
    match s(c, "method").as_str() {
        "payment_hash" => t("review:inbox.transfers.reason.paymentHash"),
        "provider_swap_id" => t("review:inbox.transfers.reason.provider"),
        "htlc_refund" => t("review:inbox.transfers.reason.refund"),
        "ownership_graph" => t("review:inbox.transfers.reason.ownership"),
        _ => {
            let minutes = match (
                epoch(&s(c, "out_occurred_at")),
                epoch(&s(c, "in_occurred_at")),
            ) {
                (Some(a), Some(b)) => Some(((b - a).abs() / 60.0).round() as usize),
                _ => None,
            };
            let time = match minutes {
                None => String::new(),
                Some(m) if m < 90 => tc("review:inbox.transfers.reason.minutes", m, &[]),
                Some(m) if m < 48 * 60 => tc(
                    "review:inbox.transfers.reason.hours",
                    ((m as f64) / 60.0).round() as usize,
                    &[],
                ),
                Some(m) => tc(
                    "review:inbox.transfers.reason.days",
                    ((m as f64) / 1440.0).round() as usize,
                    &[],
                ),
            };
            let fee = num(c, "swap_fee_msat");
            let key = if fee == 0.0 {
                "sameAmount"
            } else if fee > 0.0 {
                "closeAmount"
            } else {
                "similarAmount"
            };
            tr(
                &format!("review:inbox.transfers.reason.{key}"),
                &[("time", &time)],
            )
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    fn cand(conf: &str, conflict: u64, method: &str, policy: &str) -> Value {
        json!({"out_id":"o","in_id":"i","confidence":conf,"conflict_size":conflict,"method":method,"default_kind":"manual","default_policy":policy,"out_asset":"BTC","in_asset":"BTC","swap_fee_msat":0})
    }

    #[test]
    fn only_an_uncontested_exact_match_skips_the_review() {
        let c = [
            cand("exact", 1, "provider_swap_id", "carrying-value"),
            cand("strong", 1, "heuristic", "carrying-value"),
            cand("exact", 2, "payment_hash", "carrying-value"),
        ];
        assert!(!needs_review(&c[0]));
        assert!(needs_review(&c[1]));
        assert!(needs_review(&c[2]));
    }

    #[test]
    fn rule_terms_win() {
        let mut c = cand("exact", 1, "heuristic", "carrying-value");
        c["rule_match"] =
            json!({"rule_id":"r","rule_name":null,"kind":"peg-in","policy":"taxable"});
        assert_eq!(candidate_terms(&c), ("peg-in".into(), "taxable".into()));
    }
}
