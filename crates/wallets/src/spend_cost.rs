//! `ui.wallets.spend_cost`: what spending a wallet's coins would cost at
//! given fee rates, from the coins the last sync stored
//! (docs/reference/ai.md#spending-cost). A local estimate: it contacts
//! nothing, builds no transaction and signs nothing. Fee rates come from the
//! caller, for example a `fees` answer from `ui.backends.query`.
use serde_json::{json, Value};

/// The most fee rates one estimate takes.
pub const MAX_RATES: usize = 6;
/// Transaction overhead in vB (version, locktime, counts, segwit marker).
const OVERHEAD_VB: f64 = 10.5;

/// One coin: its amount and its script (hex).
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Coin {
    pub amount_msat: i64,
    pub script_hex: String,
}

/// A script's type and the vB one input spending it adds, when known.
pub fn script_type(script_hex: &str) -> (&'static str, Option<f64>) {
    let s = script_hex.to_ascii_lowercase();
    match (s.len(), &s) {
        (44, s) if s.starts_with("0014") => ("p2wpkh", Some(68.0)),
        (68, s) if s.starts_with("5120") => ("p2tr", Some(57.5)),
        // Assumed P2SH-wrapped P2WPKH, the common single-key case.
        (46, s) if s.starts_with("a914") && s.ends_with("87") => ("p2sh", Some(91.0)),
        (50, s) if s.starts_with("76a914") && s.ends_with("88ac") => ("p2pkh", Some(148.0)),
        // A script hash: its input size depends on the script (multisig).
        (68, s) if s.starts_with("0020") => ("p2wsh", None),
        _ => ("other", None),
    }
}

/// The vB of one output of `kind` (the consolidation's single output).
fn output_vb(kind: &str) -> f64 {
    match kind {
        "p2tr" => 43.0,
        "p2pkh" => 34.0,
        "p2sh" => 32.0,
        _ => 31.0,
    }
}

/// Per fee rate: what consolidating every coin with a known input size into
/// one output costs, and which coins cost more to spend than they hold.
pub fn estimate(coins: &[Coin], rates: &[f64]) -> Value {
    let mut by_type: std::collections::BTreeMap<&'static str, (usize, i64)> =
        std::collections::BTreeMap::new();
    let mut input_vb = 0.0;
    let mut sized = 0usize;
    let mut sized_msat = 0i64;
    let mut unknown = 0usize;
    for coin in coins {
        let (kind, vb) = script_type(&coin.script_hex);
        let entry = by_type.entry(kind).or_default();
        entry.0 += 1;
        entry.1 += coin.amount_msat;
        match vb {
            Some(vb) => {
                input_vb += vb;
                sized += 1;
                sized_msat += coin.amount_msat;
            }
            None => unknown += 1,
        }
    }
    let dominant = by_type
        .iter()
        .filter(|(kind, _)| script_type_vb(kind).is_some())
        .max_by_key(|(_, (count, _))| *count)
        .map_or("p2wpkh", |(kind, _)| *kind);
    let vsize = if sized == 0 {
        0.0
    } else {
        OVERHEAD_VB + input_vb + output_vb(dominant)
    };
    let per_rate: Vec<Value> = rates
        .iter()
        .map(|rate| {
            let fee_sat = (rate * vsize).ceil() as i64;
            let uneconomical: Vec<&Coin> = coins
                .iter()
                .filter(|c| {
                    script_type(&c.script_hex)
                        .1
                        .is_some_and(|vb| (rate * vb).ceil() as i64 * 1000 >= c.amount_msat)
                })
                .collect();
            json!({
                "sat_per_vb": rate,
                "consolidation_fee_sat": (sized > 0).then_some(fee_sat),
                "consolidation_receives_msat": (sized > 0).then(|| sized_msat - fee_sat * 1000),
                "uneconomical_coins": uneconomical.len(),
                "uneconomical_msat": uneconomical.iter().map(|c| c.amount_msat).sum::<i64>(),
            })
        })
        .collect();
    json!({
        "coins": coins.len(),
        "total_msat": coins.iter().map(|c| c.amount_msat).sum::<i64>(),
        "by_type": by_type
            .iter()
            .map(|(kind, (count, msat))| json!({
                "type": kind,
                "coins": count,
                "msat": msat,
                "input_vb": script_type_vb(kind),
            }))
            .collect::<Vec<_>>(),
        "coins_without_known_size": unknown,
        "consolidation_vsize": (sized > 0).then(|| (vsize * 100.0).round() / 100.0),
        "consolidation_output_type": (sized > 0).then_some(dominant),
        "rates": per_rate,
        "privacy": "Spending coins together in one transaction tells observers they belong to one owner (the common-input heuristic); the Privacy Mirror shows what is already linked.",
        "note": "An estimate from the coins the last sync stored, with typical input sizes per script type (P2SH assumed to wrap P2WPKH). Kassiber builds, signs and broadcasts nothing.",
    })
}

fn script_type_vb(kind: &str) -> Option<f64> {
    match kind {
        "p2wpkh" => Some(68.0),
        "p2tr" => Some(57.5),
        "p2sh" => Some(91.0),
        "p2pkh" => Some(148.0),
        _ => None,
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn coin(sat: i64, script: &str) -> Coin {
        Coin {
            amount_msat: sat * 1000,
            script_hex: script.into(),
        }
    }

    const WPKH: &str = "0014751e76e8199196d454941c45d1b3a323f1433bd6";

    #[test]
    fn consolidation_and_dust_follow_the_fee_rate() {
        let tr = format!("5120{}", "ab".repeat(32));
        let wsh = format!("0020{}", "cd".repeat(32));
        let coins = [
            coin(100_000, WPKH),
            coin(500, WPKH),
            coin(50_000, &tr),
            coin(9_000, &wsh),
        ];
        let out = estimate(&coins, &[1.0, 10.0]);
        assert_eq!(out["coins"], 4);
        assert_eq!(out["coins_without_known_size"], 1);
        // 10.5 overhead + 2 × 68 + 57.5 + one P2WPKH output (31).
        assert_eq!(out["consolidation_vsize"], 235.0);
        assert_eq!(out["consolidation_output_type"], "p2wpkh");
        assert_eq!(out["rates"][0]["consolidation_fee_sat"], 235);
        assert_eq!(out["rates"][0]["uneconomical_coins"], 0);
        assert_eq!(out["rates"][1]["consolidation_fee_sat"], 2350);
        // 500 sat cost 680 sat to spend at 10 sat/vB.
        assert_eq!(out["rates"][1]["uneconomical_coins"], 1);
        assert_eq!(out["rates"][1]["uneconomical_msat"], 500_000);
        assert_eq!(
            out["rates"][1]["consolidation_receives_msat"],
            (150_500 - 2350) * 1000
        );
    }

    #[test]
    fn script_types_are_recognised_by_shape() {
        assert_eq!(script_type(WPKH).0, "p2wpkh");
        assert_eq!(script_type(&format!("a914{}87", "00".repeat(20))).0, "p2sh");
        assert_eq!(
            script_type(&format!("76a914{}88ac", "00".repeat(20))).0,
            "p2pkh"
        );
        assert_eq!(script_type("6a04deadbeef").0, "other");
        let empty = estimate(&[], &[5.0]);
        assert!(empty["consolidation_vsize"].is_null());
        assert!(empty["rates"][0]["consolidation_fee_sat"].is_null());
    }
}
