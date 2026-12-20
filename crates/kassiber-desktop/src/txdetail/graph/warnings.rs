//! Captions, warnings (with the add/review backend action), empty states and the folded
//! technical details (GraphWarnings, GraphEmptyState, graphSupportText,
//! TransactionGraphTechnicalDetails.tsx).

use rune::{El, col, row, text};

use super::Ctx;
use super::data::Payload;
use crate::app::App;
use crate::i18n::{has, t};
use crate::icons as I;
use crate::ui::ic;

/// The caption under the title, for partial graphs only.
pub fn support_caption(p: &Payload) -> Option<String> {
    if p.support_level != "partial" {
        return None;
    }
    Some(match p.unsupported_reason.as_deref() {
        Some("confidential_values_hidden") => t("transactions:graph.confidentialSupport"),
        Some("input_prevout_values_missing") => t("transactions:graph.inputPrevoutSupport"),
        _ => t("transactions:graph.partialSupport"),
    })
}

/// `graphDiagnosticAction`: (target, label key).
fn diagnostic(p: Option<&Payload>) -> Option<(&'static str, &'static str)> {
    let p = p?;
    let codes: Vec<&str> = p.warnings.iter().map(|w| w.code.as_str()).collect();
    let liquid = p.unsupported_reason.as_deref() == Some("liquid_reference_graph_not_local")
        || codes
            .iter()
            .any(|c| c.starts_with("liquid_reference_lookup_"));
    if liquid {
        let key = if codes.contains(&"liquid_reference_lookup_unavailable") {
            "transactions:graph.addLiquidBackend"
        } else {
            "transactions:graph.reviewLiquidBackend"
        };
        return Some(("liquid", key));
    }
    if codes
        .iter()
        .any(|c| c.starts_with("bitcoin_reference_lookup_"))
    {
        let key = if codes.contains(&"bitcoin_reference_lookup_unavailable") {
            "transactions:graph.addBitcoinBackend"
        } else {
            "transactions:graph.reviewBitcoinBackend"
        };
        return Some(("bitcoin", key));
    }
    None
}

/// A settled record with nothing to draw and nothing to do about it (an exchange trade, a manual
/// entry, an asset the graph doesn't cover): the panel shows no empty state for it. A Liquid
/// record that needs a backend, a failed read, the loading state and a payload saying why its
/// references could not be read (`reference_failure`) keep theirs.
pub fn nothing_to_show(p: Option<&Payload>, loading: bool, error: Option<&str>) -> bool {
    !loading
        && error.is_none()
        && p.is_some_and(|p| {
            p.unsupported_reason.as_deref() != Some("liquid_reference_graph_not_local")
                && !reference_failure(p)
        })
        && diagnostic(p).is_none()
}

/// Warnings that explain why a record's references could not be read (`enrich` in
/// crates/journals/src/transaction_graph.rs): they stay visible with the empty state.
fn reference_failure(p: &Payload) -> bool {
    p.warnings.iter().any(|w| {
        matches!(w.level.as_deref(), Some("warning") | Some("error"))
            && matches!(
                w.code.as_str(),
                "local_reference_conflict"
                    | "invalid_reference_scope"
                    | "book_network_mismatch"
                    | "graph_lookup_failed"
                    | "graph_lookup_warning"
            )
    })
}

fn action_button(c: &Ctx, target: &'static str, key: &'static str) -> El {
    crate::ui::button::button_trailing(
        c.tk,
        format!("graph-backend-{target}"),
        crate::ui::button::Variant::Outline,
        crate::ui::button::Size::Sm,
        None,
        &t(key),
        &crate::icons::ARROW_RIGHT,
        true,
    )
    .on_press(move |a: &mut App| {
        // The web also hands Settings a deferred setup reason ("Transaction graph needs a …
        // backend"); this app's Settings takes no setup reason, so only the navigation remains.
        a.navigate(&format!("/settings#{target}"));
    })
}

fn code_text(code: &str, fallback: &str) -> String {
    let key = format!("transactions:graph.warnings.{}", code.trim());
    if has(&key) {
        t(&key)
    } else if fallback.is_empty() {
        code.to_owned()
    } else {
        fallback.to_owned()
    }
}

/// Warning and error rows (info notes stay hidden), then the backend action.
pub fn warnings(c: &Ctx, p: Option<&Payload>) -> Option<El> {
    let tk = c.tk;
    let p_ref = p?;
    let alerts: Vec<_> = p_ref
        .warnings
        .iter()
        .filter(|w| matches!(w.level.as_deref(), Some("warning") | Some("error")))
        .filter(|w| c.quarantine != Some(w.code.as_str()))
        .collect();
    if alerts.is_empty() {
        return None;
    }
    let mut out = col().key("graph-warnings").w_full().gap(tk.r(0.5));
    for w in alerts {
        out = out.child(
            row()
                .w_full()
                .gap(tk.r(0.5))
                .px(tk.r(0.75))
                .py(tk.r(0.5))
                .radius(tk.r(0.375))
                .border(1.0, tk.border)
                .fill(tk.muted.alpha(0.35))
                .role("status")
                .child(ic(&I::TRIANGLE_ALERT, tk.r(1.0), tk.warn.solid))
                .child(
                    text(code_text(&w.code, &w.message))
                        .font(tk.tsm(400.0))
                        .color(tk.fg)
                        .wrap_anywhere()
                        .grow(1.0)
                        .min_w(0.0),
                ),
        );
    }
    if let Some((target, key)) = diagnostic(p) {
        out = out.child(row().child(action_button(c, target, key)));
    }
    Some(out)
}

/// The box shown instead of a drawing: loading, error, unsupported, graphless.
pub fn empty_state(c: &Ctx, p: Option<&Payload>, loading: bool, error: Option<&str>) -> El {
    let tk = c.tk;
    let reason = p.and_then(|p| p.unsupported_reason.as_deref());
    let title = if loading {
        t("transactions:graph.loading")
    } else if error.is_some() {
        t("transactions:graph.error")
    } else if p.is_some_and(|p| p.support_level == "unsupported") {
        t("transactions:graph.unsupported")
    } else if reason == Some("liquid_reference_graph_not_local") {
        t("transactions:graph.liquidGraphless")
    } else {
        t("transactions:graph.graphless")
    };
    let body = if loading {
        t("transactions:graph.loadingBody")
    } else if let Some(e) = error {
        e.to_owned()
    } else if reason == Some("liquid_reference_graph_not_local") {
        t("transactions:graph.liquidBody")
    } else {
        t("transactions:graph.graphlessBody")
    };
    let mut inner = col()
        .grow(1.0)
        .min_w(0.0)
        .gap(tk.r(0.25))
        .child(text(title).font(tk.tsm(500.0)).color(tk.fg))
        .child(text(body).font(tk.tsm(400.0)).color(tk.muted_fg).wrap());
    if let Some((target, key)) = diagnostic(p) {
        inner = inner.child(row().mt(tk.r(0.5)).child(action_button(c, target, key)));
    }
    let boxed = row()
        .key("graph-empty")
        .w_full()
        .gap(tk.r(0.75))
        .padding(tk.r(1.0))
        .radius(tk.r(0.375))
        .border(1.0, tk.border)
        .fill(tk.muted.alpha(0.35))
        .role("status")
        .busy(loading)
        .child(
            row()
                .size(32.0, 32.0)
                .center()
                .radius(tk.r(0.375))
                .fill(tk.background)
                .child(ic(
                    if error.is_some() {
                        &I::TRIANGLE_ALERT
                    } else {
                        &I::INFO
                    },
                    tk.r(1.0),
                    tk.muted_fg,
                )),
        )
        .child(inner);
    col()
        .w_full()
        .gap(tk.r(0.5))
        .child(boxed)
        .children(warnings(c, p))
}

/// Observed technical facts inside the disclosure.
pub fn technical(c: &Ctx, p: &Payload) -> Option<El> {
    let tk = c.tk;
    let tx = p.transaction.as_ref()?;
    let fee = p
        .fee
        .as_ref()
        .and_then(|f| f.value_btc.or(f.value_sats.map(|s| s / 1e8)));
    let int = |v: f64| format!("{}", v as i64);
    let fields: Vec<(String, String, bool)> = [
        // A capped graph can show fewer rows than the transaction actually has.
        (
            "details.inputCount",
            tx.input_count
                .filter(|n| *n > p.inputs.len() as f64)
                .map(int),
            false,
        ),
        (
            "details.outputCount",
            tx.output_count
                .filter(|n| *n > p.outputs.len() as f64)
                .map(int),
            false,
        ),
        // `formatBtcAmount`: "0.00001120 BTC".
        (
            "details.networkFee",
            fee.map(crate::txdetail::draft::btc_amount),
            true,
        ),
        (
            "details.feeRate",
            tx.fee_rate_sat_vb.map(|r| format!("{r} sat/vB")),
            true,
        ),
        ("details.version", tx.version.map(int), false),
        ("details.locktime", tx.locktime.map(int), false),
        (
            "details.size",
            tx.size.map(|v| format!("{} B", v as i64)),
            false,
        ),
        (
            "details.vsize",
            tx.vsize.map(|v| format!("{} vB", v as i64)),
            false,
        ),
        (
            "details.weight",
            tx.weight.map(|v| format!("{} WU", v as i64)),
            false,
        ),
    ]
    .into_iter()
    .filter_map(|(k, v, s)| v.map(|v| (t(&format!("transactions:{k}")), v, s)))
    .collect();
    if fields.is_empty() {
        return None;
    }
    let shown = |(_, v, s): &(String, String, bool)| {
        if *s && c.hide {
            t("transactions:graph.hidden")
        } else {
            v.clone()
        }
    };
    let mut grid = col().w_full();
    for chunk in fields.chunks(2) {
        let mut r = row().w_full();
        for f in chunk {
            r = r.child(
                row()
                    .grow(1.0)
                    .px(tk.r(0.75))
                    .py(tk.r(0.375))
                    .justify_between()
                    .child(text(f.0.clone()).font(tk.txs(400.0)).color(tk.muted_fg))
                    .child(
                        text(shown(f))
                            .font(tk.txs(500.0).features("'tnum' 1"))
                            .color(tk.fg),
                    ),
            );
        }
        grid = grid.child(r);
    }
    Some(grid)
}

#[cfg(test)]
mod tests {
    use serde_json::json;

    use super::*;

    fn graphless(code: &str, level: &str) -> Payload {
        Payload::parse(&json!({
            "transaction": {"id": "t1", "chain": "bitcoin", "network": "main"},
            "supportLevel": "graphless",
            "warnings": [{"code": code, "level": level, "message": "m"}],
            "inputs": [], "outputs": [],
        }))
        .unwrap()
    }

    /// A graphless record is quiet unless a warning says why its references could not be read.
    #[test]
    fn reference_failures_keep_the_empty_state() {
        let quiet = graphless("custody_projection_stale", "warning");
        assert!(nothing_to_show(Some(&quiet), false, None));
        for code in [
            "local_reference_conflict",
            "invalid_reference_scope",
            "book_network_mismatch",
        ] {
            let p = graphless(code, "warning");
            assert!(!nothing_to_show(Some(&p), false, None), "{code}");
        }
        assert!(!nothing_to_show(None, true, None), "loading");
    }
}
