//! Above the drawing: the route card (route.rs) or the exchange transfer summary
//! (ExchangeTransferSummary.tsx), and the annotation badges (AnnotationStrip).

use rune::{Color, El, row, text};

use super::Ctx;
use super::data::{LegKey, Payload, SwapRoute};
use super::model;
use crate::app::App;
use crate::format;
use crate::i18n::{has, t};

/// The exchange summary for an exchange deposit or withdrawal, else the route card
/// (route.rs): one transaction, a swap, or a link across two transactions.
#[allow(clippy::too_many_arguments)]
pub fn route(
    c: &Ctx,
    record: &serde_json::Value,
    r: &SwapRoute,
    leg: Option<LegKey>,
    on_select: impl Fn(&mut App, LegKey) + Clone + 'static,
    layer: &mut Vec<El>,
    width: f32,
    divider: bool,
) -> El {
    let out = if let Some((direction, exchange_leg, chain_leg)) = model::exchange_transfer(r) {
        super::route::exchange_card(c, r, direction, exchange_leg, chain_leg, width)
    } else {
        super::route::card(c, record, r, leg, on_select, layer, width)
    };
    // A line under the route when the drawing (or what stands in for it) follows.
    if divider {
        out.pb(c.tk.r(0.75))
            .border_sides([0.0, 0.0, 1.0, 0.0], c.tk.border)
    } else {
        out
    }
}

/// At most eight badges, repeats collapsed into " · N".
pub fn annotations(c: &Ctx, p: &Payload, compact_route: bool) -> Option<El> {
    let tk = c.tk;
    let mut badges: Vec<(String, bool, usize)> = Vec::new();
    for a in &p.annotations {
        // A visible route already shows the movement. Its booking annotation stays
        // available with the legend. Always show warning and error annotations.
        if compact_route
            && matches!(
                a.code.as_str(),
                "booked_custody_conversion" | "booked_custody_move"
            )
            && !matches!(a.severity.as_deref(), Some("warning" | "error"))
        {
            continue;
        }
        let key = format!("transactions:graph.annotations.{}", a.code.trim());
        let label = if has(&key) {
            t(&key)
        } else {
            a.label.clone().unwrap_or_else(|| a.code.clone())
        };
        if label.is_empty() {
            continue;
        }
        if let Some(b) = badges.iter_mut().find(|b| b.0 == label) {
            b.2 += 1;
        } else if badges.len() < 8 {
            badges.push((label, a.severity.as_deref() == Some("warning"), 1));
        }
    }
    if badges.is_empty() {
        return None;
    }
    let mut r = row().key("graph-annotations").flex_wrap().gap(tk.r(0.375));
    for (label, warning, count) in badges {
        let text_value = if count > 1 {
            format!("{label} · {}", format::count(count))
        } else {
            label
        };
        let (fill, fg) = if warning {
            (tk.destructive, Color::WHITE)
        } else {
            (tk.muted, tk.fg)
        };
        r = r.child(
            row()
                .px(tk.r(0.5))
                .py(2.0)
                .radius(tk.r(0.375))
                .fill(fill)
                .child(text(text_value).font(tk.txs(500.0)).color(fg)),
        );
    }
    Some(r)
}
